//! Both clients receive only the visible page. No sorting or database work
//! runs on the render thread of the game.
use super::*;
use mkx_archive::{
    search::HintStats,
    statistics::{Frequency, MatchupChoices, Opponent},
};
use mkx_ipc::profile::{CHOICE_ROWS, RosterPage, RosterQuery, RosterRow};
use mkx_ipc::profile::{OPPONENTS, RIVAL_ROW};
use mkx_record::career::Career;
use std::cmp::{Ordering, Reverse};

#[derive(Default)]
pub(super) struct Sources {
    pub game: Option<Career>,
    pub usage: Option<Vec<Frequency>>,
    // Sources is replaced with each profile/period snapshot. Searching or paging
    // suggestions must not rescan all matches when the applied picks are unchanged.
    last_pair: RefCell<Option<PairScore>>,
    order: RefCell<RivalOrder>,
}

struct PairScore {
    picks: [u8; 2],
    against: Option<i64>,
    outcome: u8,
    choices: MatchupChoices,
    rivals: Vec<i64>,
    filtered: Option<(u8, String, Arc<[Choice]>)>,
}

#[derive(Clone, Copy)]
enum Choice {
    Fighter(u8, HintStats),
    Rival(i64, HintStats),
}
impl Choice {
    fn row(self, trend: &Trend, i: usize) -> RosterRow {
        match self {
            Choice::Fighter(key, stats) => {
                let i = usize::from(key - 30) / 5;
                let h = mkx_archive::search::fighter_hint(
                    &names::ROSTER[i],
                    usize::from(key % 5),
                    mkx_locale::english(),
                );
                RosterRow {
                    key,
                    fighter: Sources::picked_fighter(key),
                    hint: Some(fighter_hint(h, stats)),
                    ..Default::default()
                }
            }
            Choice::Rival(token, stats) => {
                let mut row = rival_row(i, token, &trend.opponents[&token]);
                row.hint = Some(rival_hint(&trend.opponents[&token], stats));
                row
            }
        }
    }
}

struct PickerModel {
    items: Arc<[Choice]>,
    trend: Arc<Trend>,
}

impl slint::Model for PickerModel {
    type Data = crate::ui::Suggestion;
    fn row_count(&self) -> usize {
        self.items.len()
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let r = self.items.get(index)?.row(&self.trend, 0);
        r.hint.map(suggestion)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

impl PairScore {
    fn options(&mut self, q: &DuelQuery, t: &Trend) -> Arc<[Choice]> {
        if let Some((field, text, rows)) = &self.filtered
            && *field == q.field
            && *text == q.search
        {
            return rows.clone();
        }
        let rows: Arc<[Choice]> = if q.field == 3 {
            let counts = &self.choices.opponents;
            if self.rivals.is_empty() && !counts.is_empty() {
                self.rivals.extend(counts.keys().copied());
                self.rivals.sort_unstable_by_key(|n| {
                    (Reverse(counts[n].count), Reverse(counts[n].last), *n)
                });
            }
            let search = mkx_archive::search::player_query(&q.search);
            self.rivals
                .iter()
                .filter(|id| search.is_empty() || t.opponents[id].search.contains(&search))
                .map(|&id| Choice::Rival(id, counts[&id]))
                .collect()
        } else {
            let stats = &self.choices.fighters[usize::from(q.field - 1)];
            mkx_archive::search::fighters(&q.search, mkx_locale::english())
                .into_iter()
                .filter_map(|h| {
                    let i = names::ROSTER.iter().position(|f| f.script == h.script)?;
                    let key = Trend::fighter_key(i, h.variation());
                    Some(Choice::Fighter(key, *stats.get(&key)?))
                })
                .collect()
        };
        self.filtered = Some((q.field, q.search.clone(), rows.clone()));
        rows
    }
}

fn compare(a: Record, b: Record, q: RosterQuery) -> Ordering {
    let order = match q.column {
        1 => a.wins.cmp(&b.wins),
        2 => a.losses.cmp(&b.losses),
        3 => {
            // A missing percentage belongs below every measured value, even on reversal.
            let missing = (a.decided() == 0).cmp(&(b.decided() == 0));
            if missing != Ordering::Equal {
                return missing;
            }
            (a.wins as u128 * b.decided() as u128).cmp(&(b.wins as u128 * a.decided() as u128))
        }
        _ => a.played().cmp(&b.played()),
    };
    (if q.ascending { order } else { order.reverse() }).then_with(|| b.played().cmp(&a.played()))
}

fn label(index: usize, v: usize) -> &'static str {
    if v == 4 {
        return tr!("Вариация неизвестна", "Unknown variation");
    }
    let f = &names::ROSTER[index];
    if mkx_locale::english() {
        f.en[v]
    } else {
        f.ru[v]
    }
}

pub(super) fn opponent_name(o: &Opponent) -> String {
    let name = mkx_ui::display_nickname(&o.name);
    let name = if name.trim().is_empty() {
        tr!("Соперник", "Opponent")
    } else {
        name.trim()
    };
    name[..name.floor_char_boundary(256.min(name.len()))].to_owned()
}

// Only identities already present in this period qualify. The history index
// contributes aliases, never observations, counts, dates or ownership.
pub(super) fn prepare_opponents(t: &mut Trend, players: Option<&mkx_archive::search::PlayerList>) {
    use std::collections::HashMap;
    if t.opponents.is_empty() {
        return;
    }
    let mut names = HashMap::<String, usize>::new();
    for rival in t.opponents.values() {
        *names
            .entry(opponent_name(rival).to_lowercase())
            .or_default() += 1;
    }
    for rival in t.opponents.values_mut() {
        rival.same_name = names[&opponent_name(rival).to_lowercase()] > 1;
    }
    let Some(players) = players else { return };
    let mut by_id: HashMap<_, _> = t.opponents.values_mut().map(|r| (r.id.get(), r)).collect();
    for i in 0..players.count() {
        let Some(p) = players.get(i) else { continue };
        let Some(o) = p
            .steam_id
            .parse::<u64>()
            .ok()
            .and_then(|id| by_id.remove(&id))
        else {
            continue;
        };
        if !p.names.is_empty() && (p.names.len() > 1 || p.names[0] != o.name) {
            for name in &p.names {
                if *name != o.name {
                    o.search.push(' ');
                    o.search.push_str(&mkx_archive::search::player_query(name));
                }
            }
            o.aliases.clone_from(&p.names);
        }
        if by_id.is_empty() {
            break;
        }
    }
}

pub(super) fn duplicate_id(rival: &Opponent) -> String {
    if rival.same_name {
        rival.id.get().to_string()
    } else {
        String::new()
    }
}

pub(super) fn activity(o: &Opponent) -> HintStats {
    HintStats {
        count: o.results.played(),
        last: o.last_day,
    }
}

pub(super) fn rival_hint(o: &Opponent, stats: HintStats) -> mkx_ipc::overlay::Hint {
    let names = if o.aliases.is_empty() {
        std::slice::from_ref(&o.name)
    } else {
        &o.aliases
    };
    player_suggestion(
        &o.id.get().to_string(),
        names.iter().map(String::as_str),
        stats,
    )
}

// Shared by the native list and the small IPC viewport. Replaced with
// Sources on an account, period, language or archive revision change.
#[derive(Default)]
struct RivalOrder {
    sort: Option<(u8, bool)>,
    all: Arc<[i64]>,
    search: Option<(String, Option<i64>)>,
    visible: Arc<[i64]>,
}

impl RivalOrder {
    fn keys(&mut self, q: RosterQuery, t: &Trend, search: &str) -> Arc<[i64]> {
        let sort = Some((q.column, q.ascending));
        if self.sort != sort {
            let mut keys = t.opponents.keys().copied().collect::<Vec<_>>();
            keys.sort_unstable_by(|a, b| {
                let a = &t.opponents[a];
                let b = &t.opponents[b];
                compare(a.results, b.results, q).then_with(|| a.id.get().cmp(&b.id.get()))
            });
            self.all = keys.into();
            self.sort = sort;
            self.search = None;
        }
        let query = (mkx_archive::search::player_query(search), q.selected);
        if self.search.as_ref() != Some(&query) {
            self.visible = if let Some(token) = q.selected {
                if t.opponents.contains_key(&token) {
                    Arc::from([token])
                } else {
                    Arc::default()
                }
            } else if query.0.is_empty() {
                self.all.clone()
            } else {
                self.all
                    .iter()
                    .copied()
                    .filter(|id| t.opponents[id].search.contains(&query.0))
                    .collect()
            };
            self.search = Some(query);
        }
        self.visible.clone()
    }
}

pub(super) fn rival_row(i: usize, token: i64, rival: &Opponent) -> RosterRow {
    RosterRow {
        hint: None,
        same_name: rival.same_name,
        key: RIVAL_ROW + i as u8,
        opponent: Some(token),
        fighter: Fighter {
            name: opponent_name(rival),
            ..Default::default()
        },
        score: score(Some(rival.results)),
    }
}

impl Sources {
    pub(super) fn rival_order(
        &self,
        q: RosterQuery,
        trend: Option<&Trend>,
        search: &str,
    ) -> Arc<[i64]> {
        trend
            .map(|t| self.order.borrow_mut().keys(q, t, search))
            .unwrap_or_default()
    }

    fn opponent_list(
        &self,
        mut q: RosterQuery,
        trend: Option<&Trend>,
        note: &str,
        search: &str,
        limit: usize,
    ) -> RosterPage {
        let keys = self.rival_order(q, trend, search);
        let total = keys.len();
        q.offset = q.offset.min(total.saturating_sub(limit));
        let note = if total > 0 {
            ""
        } else if !note.is_empty() {
            note
        } else if !search.trim().is_empty() {
            tr!(
                "Соперники не найдены. Проверьте ник или очистите поиск.",
                "No opponents found. Check the name or clear the search."
            )
        } else {
            tr!(
                "За этот период нет соперников с известным Steam ID.",
                "No opponents with a known Steam ID in this period."
            )
        };
        let rows = keys
            .iter()
            .skip(q.offset)
            .take(limit)
            .enumerate()
            .filter_map(|(i, &token)| {
                let rival = trend?.opponents.get(&token)?;
                let mut row = rival_row(i, token, rival);
                row.hint = Some(rival_hint(rival, activity(rival)));
                Some(row)
            })
            .collect();
        RosterPage {
            query: q,
            rows,
            total,
            note: note.into(),
        }
    }

    pub(super) fn table(
        &self,
        q: RosterQuery,
        t: Option<&Trend>,
        note: &str,
        search: &str,
        desktop: bool,
    ) -> RosterPage {
        if q.source == OPPONENTS {
            return self.opponent_list(q, t, note, search, q.page_size());
        }
        if let Some(token) = q.against
            && !t.is_some_and(|t| t.opponents.contains_key(&token))
        {
            return self.opponent_list(
                RosterQuery {
                    source: OPPONENTS,
                    ..Default::default()
                },
                t,
                note,
                search,
                mkx_ipc::profile::ROSTER_ROWS,
            );
        }
        self.page(q, t, note, desktop)
    }

    fn usage(&self, index: usize) -> Option<Frequency> {
        let script = names::ROSTER[index].script;
        self.usage
            .as_ref()?
            .iter()
            .copied()
            .find(|f| f.pick.fighter == script)
    }

    fn career(&self, index: usize, source: u8) -> Option<Record> {
        let s = self.game.as_ref()?.fighter(names::ROSTER[index].script)?;
        Some(Record::from(match source {
            1 => s.online,
            2 => s.offline,
            _ => s.combined()?,
        }))
    }

    fn portrait(&self, index: usize, v: usize, local: bool) -> Fighter {
        let number = if v == 0 && local {
            self.usage(index)
                .and_then(|f| f.pick.variation)
                .unwrap_or_default()
        } else {
            v
        };
        let (portrait, variation) = art::fighter_slots(names::ROSTER[index].script, number);
        Fighter {
            name: label(index, v).into(),
            portrait,
            variation,
        }
    }

    fn frequency(&self, i: usize) -> (Option<u64>, Option<u64>, u64) {
        let local = self
            .usage
            .as_ref()
            .map(|_| self.usage(i).map_or(0, |f| f.registered));
        let game = self.career(i, 1).map(|r| r.played() as u64);
        (local, game, local.max(game).unwrap_or_default())
    }

    pub(super) fn page(
        &self,
        mut q: RosterQuery,
        trend: Option<&Trend>,
        note: &str,
        desktop: bool,
    ) -> RosterPage {
        let opponent = q.against.and_then(|id| trend?.opponents.get(&id));
        let result = |t: &Trend, i: usize, v: usize| {
            opponent.map_or_else(|| t.fighters[i][v], |o| o.fighter(i, v))
        };
        let local = q.source == 0;
        let compare_usage = q.source == 4;
        let mut rows = Vec::with_capacity(names::ROSTER.len() + 4);
        for i in 0..names::ROSTER.len() {
            let value = if local {
                trend.map(|t| result(t, i, 0))
            } else {
                self.career(i, q.source)
            };
            if compare_usage || value.is_some_and(|r| r.played() > 0) {
                rows.push((i, 0, value.unwrap_or_default()));
            }
        }
        if compare_usage {
            rows.retain(|&(i, _, _)| self.frequency(i).2 > 0);
            rows.sort_by_cached_key(|&(i, _, _)| {
                let (n, _, higher) = self.frequency(i);
                Reverse((higher, n))
            });
        } else {
            rows.sort_by(|a, b| compare(a.2, b.2, q));
        }
        if let (true, Some(t), Some(key)) = (local, trend, q.expanded) {
            if let Some(pos) = rows
                .iter()
                .position(|&(i, _, _)| Trend::fighter_key(i, 0) == key)
            {
                // Keep the entire family together even when the last visible row is opened.
                if q.reveal {
                    q.offset = pos;
                }
                let index = rows[pos].0;
                let children = (1..=4).filter_map(|v| {
                    let r = result(t, index, v);
                    (r.played() != 0).then_some((index, v, r))
                });
                rows.splice(pos + 1..pos + 1, children);
            } else {
                q.expanded = None
            }
        }
        let total = rows.len();
        q.reveal = false;
        q.offset = if desktop {
            0
        } else {
            q.offset.min(total.saturating_sub(q.page_size()))
        };
        let note = if total == 0 {
            if local && !note.is_empty() {
                note
            } else if !local && !compare_usage && self.game.is_none() {
                tr!(
                    "Нет данных сохранения MKX. Запустите игру с открытым лаунчером.",
                    "No MKX save data. Start the game with the launcher open."
                )
            } else if local {
                tr!(
                    "Нет матчей с известным бойцом за этот период.",
                    "No matches with a known fighter for this period."
                )
            } else {
                tr!("Пока нет данных о персонажах.", "No fighter results yet.")
            }
        } else if compare_usage {
            tr!(
                "Онлайн за всё время. Для каждого персонажа берём большее из двух чисел.",
                "All-time online matches. We use the higher count for each fighter."
            )
        } else {
            ""
        };
        let rows = rows
            .into_iter()
            .skip(q.offset)
            .take(if desktop { total } else { q.page_size() })
            .map(|(i, v, r)| {
                let score = if compare_usage {
                    let (local, game, higher) = self.frequency(i);
                    let number = |n: Option<u64>| n.map_or_else(|| "—".into(), |x| x.to_string());
                    Score {
                        played: number(local),
                        wins: number(game),
                        losses: higher.to_string(),
                        rate: String::new(),
                    }
                } else {
                    score(Some(r))
                };
                RosterRow {
                    opponent: None,
                    hint: None,
                    same_name: false,
                    key: Trend::fighter_key(i, v),
                    fighter: self.portrait(i, v, local || compare_usage),
                    score,
                }
            })
            .collect();
        RosterPage {
            query: q,
            rows,
            total,
            note: opponent.map_or_else(
                || note.into(),
                |o| {
                    let s = score(Some(o.results));
                    format!(
                        "{}    /    {} {}    /    {} {}    /    {}",
                        opponent_name(o),
                        tr!("Победы", "Wins"),
                        s.wins,
                        tr!("Поражения", "Losses"),
                        s.losses,
                        s.rate
                    )
                },
            ),
        }
    }
}

pub(super) fn against(t: &Trend, token: i64, key: u8) -> Option<String> {
    let o = t.opponents.get(&token)?;
    if key == 0 {
        return Some(format!("{}  ·  {}", opponent_name(o), o.results.played()));
    }
    let (i, v, _) = t.fighter_row(key)?;
    let n = o.fighter(i, v).played();
    if n == 0 {
        return None;
    }
    let variation = if v == 0 {
        String::new()
    } else {
        format!(" ({})", label(i, v))
    };
    Some(format!(
        "{}{} vs {}  ·  {n}",
        label(i, 0),
        variation,
        opponent_name(o)
    ))
}

pub(super) fn metric(t: &Trend, k: u8) -> Option<String> {
    let (index, v, r) = t.fighter_row(k)?;
    let mut name = label(index, 0).to_string();
    if v != 0 {
        name.push_str(&format!(" ({})", label(index, v)));
    }
    Some(format!("{name}  ·  {}", r.played()))
}

impl Sources {
    pub(super) fn apply_picker(&self, ui: &MainWindow, trend: Option<&Arc<Trend>>) {
        let Some(trend) = trend else { return };
        let mut d = ui.get_duel();
        if d.field == 0 || d.total <= CHOICE_ROWS as i32 {
            return;
        }
        let current = self.last_pair.borrow();
        if let Some((field, _, items)) = current.as_ref().and_then(|p| p.filtered.as_ref())
            && d.field == i32::from(*field)
        {
            d.choices = ModelRc::new(PickerModel {
                items: items.clone(),
                trend: trend.clone(),
            });
            ui.set_duel(d);
        }
    }

    pub(super) fn picked_fighter(key: u8) -> Fighter {
        if key == 0 {
            return Fighter::default();
        }
        let i = usize::from(key - 30) / 5;
        let v = usize::from(key % 5);
        let (portrait, variation) = art::fighter_slots(names::ROSTER[i].script, v);
        let mut f = Fighter {
            portrait,
            variation,
            name: label(i, v).into(),
        };
        if v != 0 {
            f.name = format!("{} ({})", label(i, 0), label(i, v));
        }
        f
    }

    fn matrix(&self, t: Option<&Trend>, page: &mut u8) -> mkx_ipc::profile::MatrixPage {
        use mkx_archive::statistics::{Confidence, Strength};
        use mkx_ipc::profile::{Axis, COLUMNS, Cell, MatrixPage};
        let Some(t) = t else {
            *page = 0;
            return Default::default();
        };
        let m = &t.matrix;
        let total = m.columns.len();
        *page = (*page).min((total.saturating_sub(1) / COLUMNS) as u8);
        let start = usize::from(*page) * COLUMNS;
        let cols = &m.columns[start..(start + COLUMNS).min(total)];
        let axis = |&i: &usize| Axis {
            key: Trend::fighter_key(i, 0),
            fighter: self.portrait(i, 0, false),
        };
        let mut cells = Vec::with_capacity(cols.len() * m.rows.len());
        for &a in &m.rows {
            for &b in cols {
                let r = m.record(a, b);
                let tone = match r.confidence() {
                    Confidence::Empty => 0,
                    Confidence::Small => 1,
                    Confidence::Normal => 2,
                    Confidence::Established(s) => match s {
                        Strength::Poor => 3,
                        Strength::Negative => 4,
                        Strength::Even => 5,
                        Strength::Positive => 6,
                        Strength::Great => 7,
                    },
                };
                cells.push(Cell {
                    wins: r.wins as u64,
                    losses: r.losses as u64,
                    tenths: r.win_rate().unwrap_or_default(),
                    tone,
                });
            }
        }
        MatrixPage {
            rows: m.rows.iter().map(axis).collect(),
            columns: cols.iter().map(axis).collect(),
            total,
            cells,
        }
    }

    pub(super) fn duel(&self, mut q: DuelQuery, t: Option<&Trend>, note: &str) -> DuelPage {
        let mut p = DuelPage::default();
        if let Some(nav) = q.grid.as_mut().filter(|g| !g.detail) {
            let grid = self.matrix(t, &mut nav.page);
            if grid.rows.is_empty() {
                p.note = if note.is_empty() {
                    tr!(
                        "За этот период нет матчей с двумя известными персонажами.",
                        "No matches with two known fighters in this period."
                    )
                } else {
                    note
                }
                .into();
            }
            p.matrix = Some(Box::new(grid));
            p.query = q;
            return p;
        }
        let [mine, theirs] = q.picks.map(Self::picked_fighter);
        let mut player = Fighter::default();
        if let Some(id) = q.against {
            if let Some(rival) = t.and_then(|t| t.opponents.get(&id)) {
                player.name = opponent_name(rival);
                p.opponent_id = duplicate_id(rival);
            } else {
                player.name = tr!("Вне периода", "Outside period").into();
            }
        }
        p.labels = [mine, theirs, player];
        // A snapshot owns this bounded cache. Opening a picker, editing its
        // text or paging keeps the same projected counts and last dates.
        let mut cached = self.last_pair.borrow_mut();
        let data = t.map(|t| {
            if cached
                .as_ref()
                .is_none_or(|s| (s.picks, s.against, s.outcome) != (q.picks, q.against, q.outcome))
            {
                let choices = t.matchup_choices(q.picks, q.against, q.outcome);
                cached.replace(PairScore {
                    picks: q.picks,
                    against: q.against,
                    outcome: q.outcome,
                    choices,
                    rivals: Vec::new(),
                    filtered: None,
                });
            }
            cached.as_mut().unwrap()
        });
        if let Some(d) = data.as_ref() {
            p.score = score(Some(d.choices.score));
            p.enabled = d.choices.score.played() > 0;
        }
        match q.field {
            1..=3 => {
                if let (Some(t), Some(d)) = (t, data) {
                    let hints = d.options(&q, t);
                    p.total = hints.len();
                    if q.offset >= p.total {
                        q.offset = p.total.saturating_sub(1) / CHOICE_ROWS * CHOICE_ROWS;
                    }
                    p.choices = hints
                        .iter()
                        .skip(q.offset)
                        .take(CHOICE_ROWS)
                        .enumerate()
                        .map(|(i, h)| h.row(t, i))
                        .collect();
                } else {
                    q.offset = 0;
                }
                if p.total == 0 {
                    p.note = if q.field == 3 {
                        tr!(
                            "Нет соперников по этим условиям. Измените поиск или фильтры.",
                            "No opponents match. Change the search or filters."
                        )
                    } else {
                        tr!(
                            "Нет бойцов по этим условиям. Измените поиск или фильтры.",
                            "No fighters match. Change the search or filters."
                        )
                    }
                    .into()
                }
            }
            _ => {
                if let Some(t) = t {
                    p.highlights = t
                        .highlights
                        .iter()
                        .flatten()
                        .map(|&(picks, result)| mkx_ipc::profile::Pair {
                            picks,
                            fighters: picks.map(Self::picked_fighter),
                            score: score(Some(result)),
                        })
                        .collect();
                }
                if !p.enabled {
                    p.note = if note.is_empty() || t.is_some_and(|t| t.results.played() > 0) {
                        tr!(
                            "Нет матчей по выбранным фильтрам",
                            "No matches for these filters"
                        )
                    } else {
                        note
                    }
                    .into();
                }
            }
        }
        p.query = q;
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::career::{Split, Totals};

    #[test]
    fn mkx_rows_and_frequency_do_not_depend_on_the_launchers_period() {
        let split = Split {
            online: Totals { wins: 4, losses: 1 },
            offline: Totals { wins: 1, losses: 2 },
        };
        let other = Split {
            online: Totals { wins: 6, losses: 3 },
            ..Default::default()
        };
        let sources = Sources {
            game: Some(Career {
                totals: Default::default(),
                fighters: [("AL".to_owned(), split), ("CJ".to_owned(), other)].into(),
            }),
            usage: Some(vec![Frequency {
                pick: Pick {
                    fighter: "alien",
                    variation: Some(1),
                },
                registered: 11,
                mkx: Some(5),
            }]),
            ..Default::default()
        };
        let page = |source, column| {
            sources.page(
                RosterQuery {
                    source,
                    column,
                    ..Default::default()
                },
                None,
                "",
                false,
            )
        };
        assert!(page(0, 0).rows.is_empty());
        assert_eq!(page(1, 0).rows[0].score.played, "9");
        assert_eq!(page(1, 3).rows[0].score.played, "5");
        assert_eq!(page(2, 0).rows.len(), 1);
        assert_eq!(page(2, 0).rows[0].score.played, "3");
        assert_eq!(page(3, 0).rows[1].score.played, "8");
        let usage = page(4, 0);
        let s = &usage.rows[0].score;
        assert_eq!((&*s.played, &*s.wins, &*s.losses), ("11", "5", "11"));
        assert_eq!(usage.rows[1].score.losses, "9");
    }

    #[test]
    fn rates_sort_by_fraction_with_missing_values_always_last() {
        let a = Record {
            wins: 501,
            losses: 500,
            ..Default::default()
        };
        let b = Record {
            wins: 502,
            losses: 501,
            ..Default::default()
        };
        let unknown = Record {
            unknown: 1,
            ..Default::default()
        };
        for ascending in [false, true] {
            let q = RosterQuery {
                column: 3,
                ascending,
                ..Default::default()
            };
            assert_eq!(compare(a, b, q).is_gt(), ascending);
            assert_eq!(compare(unknown, a, q), Ordering::Greater);
        }
    }
}
