//! Indexed projection of one reconciled archive snapshot. A row is a logical match,
//! not an individual file. The worker builds it even when archive.db is unavailable.
use crate::Entry;
use jiff::{
    Span, Timestamp,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use mkx_locale::tr;
use mkx_record::names::{self, Fighter};
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::sync::Arc;

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

pub fn player_query(input: &str) -> String {
    let text = fold(input);
    let path = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(&text);
    if let Some(tail) = path.strip_prefix("steamcommunity.com/profiles/") {
        let id = tail.split(['/', '?', '#']).next().unwrap_or_default();
        if id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit()) {
            return id.to_owned();
        }
    }
    text
}

// Sortable local days live only in the in-memory search index.
fn day(date: Date) -> i32 {
    i32::from(date.year()) * 10000 + i32::from(date.month()) * 100 + i32::from(date.day())
}

fn from_day(value: i32) -> Option<Date> {
    Date::new(
        (value / 10000).try_into().ok()?,
        (value / 100 % 100) as i8,
        (value % 100) as i8,
    )
    .ok()
}

pub(crate) fn calendar_day(text: &str) -> Option<Date> {
    parse_date(text).ok().flatten().and_then(from_day)
}

pub fn today() -> Date {
    TimeZone::system().to_datetime(Timestamp::now()).date()
}

#[derive(Debug)]
enum DateIssue {
    Format,
    Calendar,
}

fn parse_date(text: &str) -> Result<Option<i32>, DateIssue> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() == 10
        && text.is_ascii()
        && text.as_bytes()[2] == b'.'
        && text.as_bytes()[5] == b'.'
        && text
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 2 | 5) || b.is_ascii_digit())
    {
        if let Ok(d) = Date::strptime("%d.%m.%Y", text)
            && d.year() > 0
        {
            return Ok(Some(day(d)));
        }
        return Err(DateIssue::Calendar);
    }
    Err(DateIssue::Format)
}

/// Validate a draft against the very same calendar rules as the archive.
/// The plugin uses the language of the active window for validation errors.
pub fn filter_days(
    from: &str,
    until: &str,
    english: bool,
) -> Result<(Option<i32>, Option<i32>), &'static str> {
    let message = |issue| match (issue, english) {
        (DateIssue::Format, true) => "Enter a date in DD.MM.YYYY format",
        (DateIssue::Format, false) => "Введите дату в формате ДД.ММ.ГГГГ",
        (DateIssue::Calendar, true) => "Invalid date. Check the day, month and year.",
        (DateIssue::Calendar, false) => "Такой даты нет. Проверьте день, месяц и год.",
    };
    let start = parse_date(from).map_err(message)?;
    let end = parse_date(until).map_err(message)?;
    if matches!((start,end),(Some(a),Some(b)) if a>b) {
        return Err(if english {
            "Start date is after end date"
        } else {
            "Дата начала позже даты окончания"
        });
    }
    Ok((start, end))
}

/// Calendar navigation is independent from the applied archive filter.
#[derive(Debug)]
pub struct CalendarPage {
    pub title: String,
    pub date: String,
    pub first_column: u32,
    pub days: u32,
    pub cursor: u32,
    pub today: u32,
    pub previous: bool,
    pub next: bool,
}

pub fn calendar_page(input: &str, fallback: &str, months: i32, days: i32) -> CalendarPage {
    let parse = |s| parse_date(s).ok().flatten().and_then(from_day);
    let today = TimeZone::system().to_datetime(Timestamp::now()).date();
    let base = parse(input).or_else(|| parse(fallback)).unwrap_or(today);
    let date = Span::new()
        .try_months(months)
        .and_then(|offset| base.checked_add(offset))
        .and_then(|d| d.checked_add(Span::new().try_days(days)?))
        .ok()
        .filter(|d| d.year() > 0)
        .unwrap_or(base);
    let first = date.first_of_month();
    let names = if mkx_locale::english() {
        [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]
    } else {
        [
            "Январь",
            "Февраль",
            "Март",
            "Апрель",
            "Май",
            "Июнь",
            "Июль",
            "Август",
            "Сентябрь",
            "Октябрь",
            "Ноябрь",
            "Декабрь",
        ]
    };
    CalendarPage {
        title: format!("{} {:04}", names[date.month() as usize - 1], date.year()),
        date: date.strftime("%d.%m.%Y").to_string(),
        first_column: first.weekday().to_monday_zero_offset() as u32,
        days: date.days_in_month() as u32,
        cursor: date.day() as u32,
        today: if first == today.first_of_month() {
            today.day() as u32
        } else {
            0
        },
        previous: date.year() > 1 || date.month() > 1,
        next: date.year() < 9999 || date.month() < 12,
    }
}

pub(super) fn local_time(zone: &TimeZone, timestamp: i64) -> Option<DateTime> {
    if !(1..=253402300799).contains(&timestamp) {
        return None;
    }
    Some(zone.to_datetime(Timestamp::from_second(timestamp).ok()?))
}

fn day_pair(today: Date) -> [String; 2] {
    let label = |d: Date| format!("{:02}.{:02}.{:04}", d.day(), d.month(), d.year());
    [
        label(today),
        Span::new()
            .try_days(-1)
            .and_then(|span| today.checked_add(span))
            .map(label)
            .unwrap_or_default(),
    ]
}

/// Calendar dates in the same time zone as the history, including DST changes.
pub fn relative_days() -> [String; 2] {
    day_pair(today())
}

#[test]
fn relative_dates_cross_year_and_leap_day() {
    let parse = |s| parse_date(s).ok().flatten().and_then(from_day);
    assert_eq!(
        day_pair(parse("01.01.2026").unwrap()),
        ["01.01.2026", "31.12.2025"]
    );
    assert_eq!(
        day_pair(parse("01.03.2024").unwrap()),
        ["01.03.2024", "29.02.2024"]
    );
}

pub fn date_label(entry: &Entry) -> String {
    timestamp_label(entry.meta.saved_unix)
}

pub fn timestamp_label(timestamp: i64) -> String {
    let Some(t) = local_time(&TimeZone::system(), timestamp) else {
        return "—".into();
    };
    format!(
        "{:02}.{:02}.{:04} {:02}:{:02}",
        t.day(),
        t.month(),
        t.year(),
        t.hour(),
        t.minute()
    )
}

pub fn fighter_label(entry: &Entry, side: usize) -> String {
    names::russian_label(&entry.meta.info, side)
}

// Treat punctuation in names such as Sub-Zero and D'Vorah as optional.
fn fighter_query(text: &str) -> String {
    fold(text).chars().filter(|c| c.is_alphanumeric()).collect()
}

fn search_names(f: &Fighter, n: usize) -> String {
    let aliases: &[&str] = match f.script {
        "cagejr" => &["кесси кейдж"],
        "raiden" => &["рейден", "рэйден"],
        "ermac" => &["эрмак"],
        "aztec" => &["котал кан"],
        "kunglao" => &["кунг лао"],
        "kunglaojr" => &["кунг джин"],
        "ladybug" => &["двора"],
        "liukang" => &["лю канг"],
        "quanchi" => &["куань чи"],
        "sonya" => &["соня блэйд"],
        _ => &[],
    };
    let mut keys = vec![fighter_query(f.en[0])];
    if n != 0 {
        keys.push(fighter_query(&format!("{} {}", f.en[0], f.en[n])));
    }
    for name in std::iter::once(f.ru[0]).chain(aliases.iter().copied()) {
        keys.push(fighter_query(name));
        if n != 0 {
            keys.push(fighter_query(&format!("{name} {}", f.ru[n])));
        }
    }
    if (f.script, n) == ("jason", 3) {
        keys.push(fighter_query("Джейсон Неостановимый"));
    }
    keys.join("|")
}

#[derive(Debug)]
pub struct FighterHint {
    pub script: &'static str,
    pub key: String,
    pub label: String,
    pub alternate: String,
    pub all: bool,
    variation: usize,
}
impl FighterHint {
    pub fn variation(&self) -> usize {
        self.variation
    }
}

pub fn fighter_hint(fighter: &Fighter, n: usize, english: bool) -> FighterHint {
    let n = if n <= 3 { n } else { 0 };
    let label = |names: [&str; 4]| {
        if n == 0 {
            names[0].to_owned()
        } else {
            format!("{} — {}", names[0], names[n])
        }
    };
    FighterHint {
        script: fighter.script,
        key: if n == 0 {
            fighter.script.to_owned()
        } else {
            format!("{}{n}", fighter.script)
        },
        label: label(if english { fighter.en } else { fighter.ru }),
        alternate: label(if english { fighter.ru } else { fighter.en }),
        all: n == 0,
        variation: n,
    }
}

/// Catalogue matching is shared by history and both sides of a matchup.
pub fn fighters(input: &str, english: bool) -> Vec<FighterHint> {
    let query = fighter_query(input);
    static TERMS: std::sync::OnceLock<Vec<(&Fighter, usize, String)>> = std::sync::OnceLock::new();
    let terms = TERMS.get_or_init(|| {
        names::ROSTER
            .iter()
            .flat_map(|f| (0..=3).map(move |n| (f, n, search_names(f, n))))
            .collect()
    });
    let mut hints = Vec::new();
    for &(fighter, n, ref names) in terms {
        if !names.contains(&query) {
            continue;
        }
        hints.push(fighter_hint(fighter, n, english));
    }
    hints.sort_by(|a, b| a.label.cmp(&b.label));
    hints
}

#[derive(Debug, Default)]
pub struct Filters<'a> {
    pub player: &'a str,
    pub fighter: &'a str,
    pub fighter_key: &'a str,
    pub from: &'a str,
    pub until: &'a str,
    pub favorites: bool,
    pub recorded: bool,
    pub kind: i32,
    pub viewer: &'a str,
    /// All, win, loss, draw, interrupted, unknown.
    pub outcome: i32,
    /// Current profile, P1, P2, unique side matching the player search.
    pub perspective: i32,
}

/// One Steam identity across the entire archive, independent of active filters.
#[derive(Debug, PartialEq, Eq)]
pub struct PlayerHint {
    pub steam_id: String,
    pub names: Vec<String>,
    pub matches: usize,
    pub last_date: Option<Date>,
}

/// One logical match per choice, even for mirror matches and duplicate files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HintStats {
    pub count: usize,
    pub last: Option<Date>,
}

impl HintStats {
    pub(crate) fn add(&mut self, date: Option<Date>) {
        self.count += 1;
        self.last = self.last.max(date);
    }

    pub fn label(self) -> String {
        if self.count == 0 {
            return String::new();
        }
        let date = self
            .last
            .map(|d| d.strftime("%d.%m.%Y").to_string())
            .unwrap_or_else(|| "—".into());
        tr!(
            format,
            "Матчей: {} · Последний: {date}",
            "Matches: {} · Last: {date}",
            self.count
        )
    }
}

struct IndexedPlayer {
    hint: PlayerHint,
    terms: Vec<String>,
}

impl IndexedPlayer {
    fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || self.hint.steam_id.starts_with(q)
            || self.terms.iter().any(|name| name.contains(q))
    }
}

/// A lazy desktop projection. An empty field only shares the immutable index.
pub struct PlayerList {
    rows: Arc<[IndexedPlayer]>,
    indices: Option<Vec<usize>>,
}
impl std::fmt::Debug for PlayerList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerList")
            .field("count", &self.count())
            .finish_non_exhaustive()
    }
}
impl PlayerList {
    pub fn count(&self) -> usize {
        self.indices.as_ref().map_or(self.rows.len(), Vec::len)
    }
    pub fn get(&self, i: usize) -> Option<&PlayerHint> {
        let row = if let Some(ids) = &self.indices {
            *ids.get(i)?
        } else {
            i
        };
        Some(&self.rows.get(row)?.hint)
    }
}

pub struct SearchIndex {
    players: Arc<[IndexedPlayer]>,
    picks: HashMap<&'static str, [HintStats; 4]>,
    db: Connection,
    rows: usize,
    // At most one ordered ID list per snapshot. No entries, paths or UI state.
    previous: std::cell::RefCell<Option<Selection>>,
}

impl std::fmt::Debug for SearchIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchIndex")
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

struct Selection {
    sql: String,
    args: Vec<rusqlite::types::Value>,
    ids: Vec<usize>,
}

impl SearchIndex {
    pub fn build(entries: &[Entry]) -> rusqlite::Result<Self> {
        let zone = TimeZone::system();
        let mut picks = HashMap::<&'static str, [HintStats; 4]>::new();
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch("CREATE TABLE matches(id INTEGER PRIMARY KEY, day INTEGER, favorite INTEGER, outcome INTEGER, recorded INTEGER, kind INTEGER, private_match INTEGER);
            CREATE TABLE aliases(steam TEXT, name TEXT, nick TEXT, latest INTEGER,
                PRIMARY KEY(steam,name)) WITHOUT ROWID;
            CREATE TABLE sides(id INTEGER, side INTEGER, nick TEXT, steam TEXT, fighter TEXT, script TEXT, trait TEXT, PRIMARY KEY(id,side)) WITHOUT ROWID;")?;
        {
            let mut add = tx.prepare("INSERT INTO matches VALUES(?,?,?,?,?,?,?)")?;
            let mut side = tx.prepare("INSERT INTO sides VALUES(?,?,?,?,?,?,?)")?;
            let mut add_name = tx.prepare(
                "INSERT INTO aliases VALUES(?,?,?,?)
                ON CONFLICT(steam,name) DO UPDATE SET latest=max(latest,excluded.latest)",
            )?;
            for (id, e) in entries.iter().enumerate() {
                let id = id as i64;
                let date = local_time(&zone, e.meta.saved_unix).map(|t| day(t.date()));
                let local = e.local_match().is_some();
                let anonymous: [mkx_record::Player; 2] = Default::default();
                let players = if local { &anonymous } else { &e.meta.players };
                let aliases = if local { &[][..] } else { e.aliases.as_slice() };
                for (steam, name) in players
                    .iter()
                    .filter_map(|p| Some((p.steam_id.as_ref()?, p.name.as_ref()?)))
                    .chain(aliases.iter().map(|(id, name)| (id, name)))
                {
                    if !name.is_empty() {
                        add_name.execute(params![steam, name, fold(name), e.meta.saved_unix])?;
                    }
                }
                let outcome = e.match_data.as_ref().map_or(0, |m| m.outcome());
                let mode = e.match_data.as_ref().and_then(|d| d.mode());
                add.execute(params![
                    id,
                    date,
                    e.meta.favorite,
                    outcome,
                    e.path().is_some(),
                    match mode {
                        m if mkx_record::match_data::is_hill(m) => 2,
                        m if mkx_record::match_data::is_survivor(m) => 7,
                        Some("GM_PLAYER_MATCH_ON_1V1") => 3,
                        Some("GM_PRIVATE_MATCH_ON_1V1") => 4,
                        _ if local => 5,
                        _ if e.match_data.as_ref().and_then(|d| d.online()) == Some(true) => 1,
                        _ => 6,
                    },
                    matches!(
                        mode,
                        Some(
                            "GM_PRIVATE_MATCH_ON_1V1"
                                | crate::sets::PRIVATE_KOTH
                                | mkx_record::match_data::PRIVATE_SURVIVOR
                        )
                    )
                ])?;
                let mut first = None;
                for (i, p) in players.iter().enumerate() {
                    let identity = names::side(&e.meta.info, i);
                    if let Some((fighter, n)) = identity {
                        let group = picks.entry(fighter.script).or_default();
                        let when = date.and_then(from_day);
                        if first.is_none_or(|(script, _)| script != fighter.script) {
                            group[0].add(when);
                        }
                        if (1..=3).contains(&n) && first != Some((fighter.script, n)) {
                            group[n].add(when);
                        }
                        first = Some((fighter.script, n));
                    }
                    side.execute(params![
                        id,
                        i as i64 + 1,
                        fold(p.name.as_deref().unwrap_or_default()),
                        p.steam_id.as_deref().unwrap_or_default(),
                        identity.map_or_else(
                            || fighter_query(&fighter_label(e, i)),
                            |(f, n)| search_names(f, n)
                        ),
                        identity.map(|(f, _)| f.script),
                        identity
                            .filter(|(_, n)| *n != 0)
                            .map(|(f, n)| format!("{}{n}", f.script)),
                    ])?;
                }
            }
        }
        tx.execute_batch(
            "CREATE INDEX by_day ON matches(day);
            CREATE INDEX by_outcome ON matches(outcome);
            CREATE INDEX by_steam ON sides(steam);
            CREATE INDEX by_nick ON sides(nick);
            CREATE INDEX by_fighter ON sides(script);
            CREATE INDEX by_trait ON sides(trait);",
        )?;
        tx.commit()?;
        let players = Self::index_players(&db)?;
        Ok(Self {
            players: players.into(),
            picks,
            db,
            rows: entries.len(),
            previous: Default::default(),
        })
    }

    /// Reflect a successful file edit before the next directory scan completes.
    /// The index is the position in the same snapshot used by `build`.
    pub fn set_favorite(&self, index: usize, favorite: bool) -> rusqlite::Result<bool> {
        self.previous.take();
        self.db
            .execute(
                "UPDATE matches SET favorite=?1 WHERE id=?2",
                params![favorite, index as i64],
            )
            .map(|changed| changed == 1)
    }

    /// A restored recording becomes searchable before the directory scan finishes.
    pub fn set_recorded(&self, index: usize, recorded: bool) -> rusqlite::Result<bool> {
        self.previous.take();
        self.db
            .execute(
                "UPDATE matches SET recorded=?1 WHERE id=?2",
                params![recorded, index as i64],
            )
            .map(|changed| changed == 1)
    }

    /// Match any historical name, then return all aliases for each matching ID.
    /// Counting distinct logical rows also handles the same ID in both slots.
    // Aggregate once on the worker that builds the in-memory index. Focusing
    // a field, scrolling or changing language needs no SQL.
    fn index_players(db: &Connection) -> rusqlite::Result<Vec<IndexedPlayer>> {
        let mut stmt = db.prepare(
            "WITH hits AS (
                 SELECT steam, count(DISTINCT id) AS total, max(day) AS last_day
                 FROM sides JOIN matches USING(id)
                 WHERE length(steam)=17 AND steam NOT GLOB '*[^0-9]*'
                 GROUP BY steam
             )
             SELECT steam,total,last_day,name,nick FROM hits LEFT JOIN aliases USING(steam)
             ORDER BY last_day DESC,total DESC,steam,latest DESC,name",
        )?;
        let mut rows = stmt.query([])?;
        let mut hints = Vec::<IndexedPlayer>::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if hints.last().is_none_or(|h| h.hint.steam_id != id) {
                hints.push(IndexedPlayer {
                    hint: PlayerHint {
                        steam_id: id,
                        names: Vec::new(),
                        matches: row.get::<_, i64>(1)? as usize,
                        last_date: row.get::<_, Option<i32>>(2)?.and_then(from_day),
                    },
                    terms: Vec::new(),
                });
            }
            if let Some(name) = row.get::<_, Option<String>>(3)? {
                let item = hints.last_mut().unwrap();
                item.hint.names.push(name);
                item.terms.push(row.get(4)?);
            }
        }
        Ok(hints)
    }

    pub fn players(&self, input: &str) -> impl Iterator<Item = &PlayerHint> {
        let q = player_query(input);
        self.players
            .iter()
            .filter(move |p| p.matches(&q))
            .map(|p| &p.hint)
    }

    pub fn player_list(&self, input: &str) -> PlayerList {
        let q = player_query(input);
        let indices = (!q.is_empty()).then(|| {
            self.players
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.matches(&q).then_some(i))
                .collect()
        });
        PlayerList {
            rows: self.players.clone(),
            indices,
        }
    }

    pub fn fighter_hints(
        &self,
        input: &str,
        english: bool,
    ) -> impl Iterator<Item = (FighterHint, HintStats)> {
        fighters(input, english).into_iter().filter_map(|h| {
            let stats = *self.picks.get(h.script)?.get(h.variation())?;
            (stats.count != 0).then_some((h, stats))
        })
    }

    pub fn select(&self, f: &Filters<'_>) -> Result<Vec<usize>, &'static str> {
        self.select_sides(f, false)
    }

    pub fn select_opponent(&self, f: &Filters<'_>) -> Result<Vec<usize>, &'static str> {
        self.select_sides(f, true)
    }

    fn select_sides(
        &self,
        f: &Filters<'_>,
        exclude_owner: bool,
    ) -> Result<Vec<usize>, &'static str> {
        let (from, until) = filter_days(f.from, f.until, mkx_locale::english())?;
        let player = player_query(f.player);
        let fighter = fighter_query(f.fighter);
        const ALL: &str = "SELECT id FROM matches WHERE 1";
        let mut sql = String::from(ALL);
        let mut args = Vec::<rusqlite::types::Value>::new();
        if f.kind == 1 {
            sql.push_str(" AND (kind BETWEEN 1 AND 4 OR kind=7)");
        } else if f.kind == 4 {
            sql.push_str(" AND private_match=1");
        } else if f.kind != 0 {
            sql.push_str(" AND kind=?");
            args.push(f.kind.into());
        }
        if f.recorded {
            sql.push_str(" AND recorded=1");
        }
        if f.favorites {
            sql.push_str(" AND favorite=1");
        }
        if let Some(d) = from {
            sql.push_str(" AND day>=?");
            args.push(d.into());
        }
        if let Some(d) = until {
            sql.push_str(" AND day<=?");
            args.push(d.into());
        }
        match f.outcome {
            1 | 2 => sql.push_str(" AND outcome IN (1,2)"),
            3 => sql.push_str(" AND outcome=3"),
            4 => sql.push_str(" AND outcome=4"),
            5 => sql.push_str(" AND outcome=0"),
            _ => {}
        }
        let relative = matches!(f.outcome, 1 | 2);
        let searched = relative && f.perspective == 3;
        if searched && player.is_empty() {
            return Err(tr!(
                "Укажите ник или Steam ID игрока",
                "Enter a nickname or Steam ID"
            ));
        }
        // Match a unique side in one grouped pass, never once per outer match.
        let relative_set = if f.outcome == 1 {
            " AND (id,outcome) IN (SELECT id,min(side) FROM sides WHERE "
        } else {
            " AND (id,outcome) IN (SELECT id,3-min(side) FROM sides WHERE "
        };
        if !player.is_empty() {
            let full = player.len() == 17 && player.bytes().all(|b| b.is_ascii_digit());
            let predicate = if full {
                args.push(player.into());
                "steam=?"
            } else {
                args.push(player.clone().into());
                args.push(player.into());
                "(instr(nick,?)>0 OR instr(steam,?)=1)"
            };
            sql.push_str(if searched {
                relative_set
            } else {
                " AND id IN (SELECT id FROM sides WHERE "
            });
            sql.push_str(predicate);
            if exclude_owner {
                sql.push_str(" AND steam<>?");
                args.push(f.viewer.to_owned().into());
            }
            if searched {
                sql.push_str(" GROUP BY id HAVING count(*)=1");
            }
            sql.push(')');
        }
        if !f.fighter.trim().is_empty() && fighter.is_empty() {
            return Ok(Vec::new());
        }
        if !f.fighter_key.is_empty() {
            sql.push_str(" AND id IN (SELECT id FROM sides WHERE script=? OR trait=?)");
            args.push(f.fighter_key.to_owned().into());
            args.push(f.fighter_key.to_owned().into());
        } else if !fighter.is_empty() {
            sql.push_str(" AND id IN (SELECT id FROM sides WHERE instr(fighter,?)>0)");
            args.push(fighter.into());
        }
        if relative && !searched {
            if f.perspective == 0 {
                if f.viewer.is_empty() {
                    return Err(tr!(
                        "Нет активного профиля Steam. Выберите игрока",
                        "No active Steam profile. Select a player"
                    ));
                }
                sql.push_str(relative_set);
                sql.push_str("steam=? GROUP BY id HAVING count(*)=1)");
                args.push(f.viewer.to_owned().into());
            } else {
                sql.push_str(if f.outcome == 1 {
                    " AND outcome=?"
                } else {
                    " AND outcome<>?"
                });
                args.push(f.perspective.into());
            }
        }
        if sql == ALL {
            // IDs are the gapless entry indices assigned by build().
            return Ok((0..self.rows).collect());
        }
        sql.push_str(" ORDER BY id");
        // Compare both the generated predicates and every bound parameter.
        // Set grouping, page offsets, profile scopes and sorting happen later.
        if let Some(last) = self.previous.borrow().as_ref()
            && last.sql == sql
            && last.args == args
        {
            return Ok(last.ids.clone());
        }
        let error = tr!("Не удалось применить фильтр", "Could not apply filter");
        let mut stmt = self.db.prepare(&sql).map_err(|_| error)?;
        let ids = stmt
            .query_map(rusqlite::params_from_iter(&args), |r| {
                Ok(r.get::<_, i64>(0)? as usize)
            })
            .map_err(|_| error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| error)?;
        self.previous.replace(Some(Selection {
            sql,
            args,
            ids: ids.clone(),
        }));
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::{Meta, Player, match_data::MatchData};
    const A: &str = "76561197960265729";
    const B: &str = "76561197960265730";

    fn entry(code: u8, stamp: &str) -> Entry {
        let saved_unix = if stamp.is_empty() {
            0
        } else {
            TimeZone::system()
                .to_ambiguous_timestamp(DateTime::strptime("%Y-%m-%d %H:%M:%S", stamp).unwrap())
                .unambiguous()
                .unwrap()
                .as_second()
        };
        let mut meta = Meta {
            saved_unix,
            players: [
                Player {
                    name: Some("Алёна".into()),
                    steam_id: Some(A.into()),
                },
                Player {
                    name: Some("Two".into()),
                    steam_id: Some(B.into()),
                },
            ],
            ..Default::default()
        };
        meta.info.fighters = vec!["kano_c".into(), "cagejr_o".into()];
        meta.info.variations = vec!["kano1".into(), "cagejr3".into()];
        Entry {
            recording: crate::Recording::Available("renamed.mkxr".into()),
            match_id: None,
            origin: crate::MatchOrigin::File,
            hill_side: None,
            game_len: 0,
            duplicates: Vec::new(),
            aliases: Vec::new(),
            meta,
            match_data: (code != 0)
                .then(|| MatchData::parse(&[1, 0, 0, 0, code, 0, 1, 0, 255, 255, 0, 0]).unwrap()),
        }
    }

    #[test]
    fn hints_group_names_across_sides_and_count_only_logical_matches() {
        let first = entry(1, "2026-12-01 10:00:00");
        let mut copy = first.clone();
        copy.meta.players[0].name = Some("Alternate".into());
        let mut renamed = entry(1, "2026-12-07 10:00:00");
        renamed.meta.players.swap(0, 1);
        renamed.meta.players[1].name = Some("New".into());
        let entries = crate::unique(vec![
            (renamed, None),
            (first, Some([1; 32])),
            (copy, Some([1; 32])),
        ]);
        let search = SearchIndex::build(&entries).unwrap();
        assert!(search.players("А").any(|h| h.steam_id == A));
        assert_eq!(search.players("").count(), 2);
        let hints = search.players("АлЕ").collect::<Vec<_>>();
        assert_eq!(hints.len(), 1);
        let hint = &hints[0];
        assert_eq!(hint.steam_id, A);
        assert_eq!(hint.matches, 2);
        assert_eq!(hint.last_date, Date::new(2026, 12, 7).ok());
        assert_eq!(hint.names, ["New", "Alternate", "Алёна"]);
        assert_eq!(search.players("ALT").collect::<Vec<_>>(), hints);
        assert_eq!(
            search
                .players("https://steamcommunity.com/profiles/76561197960265729/")
                .collect::<Vec<_>>(),
            hints
        );
        assert_eq!(
            search
                .select(&Filters {
                    player: &hint.steam_id,
                    ..Default::default()
                })
                .unwrap(),
            [0, 1]
        );
        assert_eq!(search.players("765611").count(), 2);
    }

    #[test]
    fn namesakes_missing_ids_and_unknown_dates() {
        let mut first = entry(1, "");
        first.meta.players[1].name = Some("Алёна".into());
        let mut second = first.clone();
        second.meta.players[1] = second.meta.players[0].clone();
        let mut third = first.clone();
        third.meta.players[0].steam_id = None;
        third.meta.players[1].name = Some("\u{200b}\u{2800}".into());
        let search = SearchIndex::build(&[first, second, third]).unwrap();
        let hints = search.players("АЛЁ").collect::<Vec<_>>();
        assert_eq!(hints.len(), 2);
        assert_eq!(hints[0].steam_id, A);
        assert_eq!(hints[1].steam_id, B);
        assert!(
            hints
                .iter()
                .all(|h| h.matches == 2 && h.last_date.is_none())
        );
        assert_eq!(
            search.players("\u{200b}\u{2800}").collect::<Vec<_>>(),
            hints[1..]
        );
        assert!(search.players("%_").next().is_none());
    }

    #[test]
    fn both_locales_and_missing_first_trait() {
        let mut a = entry(0, "");
        a.meta.info.fighters = vec!["triborg_a".into(), "reptile_b".into()];
        a.meta.info.variations = vec!["reptile2".into()];
        let mut b = entry(0, "");
        b.meta.info.fighters = vec!["jax_a".into(), "subzero_b".into()];
        b.meta.info.variations = vec!["jax1".into(), "subzero1".into()];
        let index = SearchIndex::build(&[a, b]).unwrap();
        for (text, expected) in [
            ("рептил", 0),
            ("NIMBLE", 0),
            ("ловк", 0),
            ("Reptile", 0),
            ("ТЯЖЕЛОЕ", 1),
            ("тяжёлое", 1),
            ("Sub Zero", 1),
            ("саб-зиро", 1),
        ] {
            assert_eq!(
                index
                    .select(&Filters {
                        fighter: text,
                        ..Default::default()
                    })
                    .unwrap(),
                [expected]
            );
        }
    }

    #[test]
    fn history_choices_count_distinct_matches_on_either_side() {
        let mut a = entry(0, "2026-12-01 10:00:00");
        a.meta.info.fighters = vec!["reptile_a".into(), "reptile_b".into()];
        a.meta.info.variations = vec!["reptile2".into(), "reptile2".into()];
        let mut b = entry(0, "2026-12-07 10:00:00");
        b.meta.info.fighters = a.meta.info.fighters.clone();
        b.meta.info.variations = vec!["reptile1".into(), "reptile2".into()];
        let index = SearchIndex::build(&[a, b]).unwrap();
        let all: HashMap<_, _> = index
            .fighter_hints("", false)
            .map(|(h, s)| (h.key, s))
            .collect();
        assert_eq!(all.len(), 3);
        assert_eq!(all["reptile"].count, 2);
        assert_eq!(all["reptile1"].count, 1);
        assert_eq!(all["reptile2"].count, 2);
        assert_eq!(all["reptile"].last, Date::new(2026, 12, 7).ok());
        assert_eq!(index.fighter_hints("р", true).count(), 3);
        assert_eq!(index.fighter_hints("Nimble", false).count(), 1);
    }

    #[test]
    fn localized_hints_before_overlay_limit() {
        for english in [true, false] {
            let hints = fighters("an", english);
            assert!(hints.len() > 5);
            assert!(hints.windows(2).all(|p| p[0].label <= p[1].label));
        }
        assert_eq!(fighters("an", true)[0].label, "Alien — Tarkatan");
        for text in ["Неостановимый", "Джейсон — Неудержимый", "unstoppable"]
        {
            let hints = fighters(text, false);
            assert_eq!(hints.len(), 1);
            assert_eq!(hints[0].key, "jason3");
            assert_eq!(hints[0].label, "Джейсон — Неудержимый");
            assert_eq!(hints[0].alternate, "Jason — Unstoppable");
        }
        assert_eq!(
            fighters("Кесси Кейдж — Спецоперация", true)[0].key,
            "cagejr3"
        );
    }

    #[test]
    fn fighter_hints_select_exact_script_or_trait_in_both_languages() {
        assert!(!fighters("р", false).is_empty());
        assert_eq!(fighters("РЕПТИЛ", false).len(), 4);
        assert!(fighters("reptile", false)[0].all);
        assert_eq!(fighters("nimble", false)[0].label, "Рептилия — Ловкий");
        assert_eq!(fighters("ловк", false)[0].key, "reptile2");
        assert_eq!(fighters("тяжелое", false)[0].key, "jax1");
        let mut entries = Vec::new();
        for f in names::ROSTER {
            for n in 1..=3 {
                let mut e = entry(0, "");
                e.meta.info.fighters = vec![format!("{}_a", f.script)];
                e.meta.info.variations = vec![format!("{}{n}", f.script)];
                entries.push(e);
            }
        }
        let search = SearchIndex::build(&entries).unwrap();
        for (i, f) in names::ROSTER.iter().enumerate() {
            for n in 0..=3 {
                let key = if n == 0 {
                    f.script.to_owned()
                } else {
                    format!("{}{n}", f.script)
                };
                let expected = if n == 0 {
                    vec![3 * i, 3 * i + 1, 3 * i + 2]
                } else {
                    vec![3 * i + n - 1]
                };
                for (input, english) in [(f.ru[n], true), (f.en[n], false)] {
                    let hints = fighters(input, english);
                    let selected = hints.iter().find(|h| h.key == key).unwrap();
                    assert_eq!(
                        search
                            .select(&Filters {
                                fighter: &selected.label,
                                fighter_key: &selected.key,
                                ..Default::default()
                            })
                            .unwrap(),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn calendar_navigation() {
        let feb = calendar_page("", "31.01.2024", 1, 0);
        assert_eq!((feb.first_column, feb.days, feb.cursor), (3, 29, 29));
        assert_eq!(calendar_page(&feb.date, "", 0, 1).date, "01.03.2024");
        assert_eq!(calendar_page("01.01.2026", "", 0, -1).date, "31.12.2025");
        assert_eq!(calendar_page("bad", "01.03.2025", -1, 0).days, 28);
        assert!(!calendar_page("01.01.0001", "", -1, 0).previous);
        assert!(!calendar_page("31.12.9999", "", 1, 0).next);
        assert_eq!(calendar_page("31.12.9999", "", 1, 0).date, "31.12.9999");
        assert_eq!(calendar_page("01.01.0001", "", 0, -1).date, "01.01.0001");
        for offset in [i32::MIN, i32::MAX] {
            assert_eq!(
                calendar_page("01.01.2026", "", offset, 0).date,
                "01.01.2026"
            );
        }
    }

    #[test]
    fn local_search_days_round_trip_across_midnight() {
        let zone = TimeZone::fixed(jiff::tz::offset(3));
        let midnight = "2024-02-29T21:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        for (delta, text) in [(-1, "29.02.2024"), (0, "01.03.2024")] {
            let date = local_time(&zone, midnight + delta).unwrap().date();
            let key = parse_date(text).unwrap().unwrap();
            assert_eq!(day(date), key);
            assert_eq!(from_day(key), Some(date));
        }
        for invalid in [i64::MIN, -1, 0, i64::MAX] {
            assert!(local_time(&zone, invalid).is_none());
        }
    }

    #[test]
    fn filter_draft_validates_real_dates_both_languages_and_open_ends() {
        assert_eq!(
            filter_days("29.02.2024", "", false),
            Ok((Some(20240229), None))
        );
        assert_eq!(
            filter_days("", "31.12.2024", true),
            Ok((None, Some(20241231)))
        );
        assert_eq!(
            filter_days("2", "", false),
            Err("Введите дату в формате ДД.ММ.ГГГГ")
        );
        assert_eq!(
            filter_days("29.02.2025", "", true),
            Err("Invalid date. Check the day, month and year.")
        );
        assert_eq!(
            filter_days("15.12.2026", "01.12.2026", true),
            Err("Start date is after end date")
        );
        assert_eq!(
            filter_days("01.01.2026", "31.12.2025", false),
            Err("Дата начала позже даты окончания")
        );
    }

    #[test]
    fn inclusive_local_calendar_and_unknown_dates() {
        let a = entry(1, "2026-12-01 00:00:00");
        assert_eq!(date_label(&a), "01.12.2026 00:00");
        let index = SearchIndex::build(&[
            a,
            entry(2, "2026-12-07 23:59:59"),
            entry(0, "2026-12-08 00:00:00"),
            entry(0, ""),
        ])
        .unwrap();
        let mut f = Filters {
            from: "01.12.2026",
            until: "07.12.2026",
            ..Default::default()
        };
        assert_eq!(index.select(&f).unwrap(), [0, 1]);
        f.from = "07.12.2026";
        assert_eq!(index.select(&f).unwrap(), [1]);
        f.until = "";
        assert_eq!(index.select(&f).unwrap(), [1, 2]);
        f.from = "";
        f.until = "01.12.2026";
        assert_eq!(index.select(&f).unwrap(), [0]);
        f.from = "03.12.2026";
        assert!(index.select(&f).is_err());
        assert!(parse_date("29.02.2024").is_ok());
        for invalid in ["31.04.2026", "29.02.2025", "..", "01.01.0000", "1.1.2026"] {
            assert!(parse_date(invalid).is_err());
        }
    }

    #[test]
    fn recorded_filter_combines_with_history_search() {
        let file = entry(1, "2026-12-07 23:59:59");
        let mut history = file.clone();
        history.recording = crate::Recording::NotSaved;
        let index = SearchIndex::build(&[history, file]).unwrap();
        let mut query = Filters {
            player: "Алёна",
            ..Default::default()
        };
        assert_eq!(index.select(&query).unwrap(), [0, 1]);
        query.recorded = true;
        assert_eq!(index.select(&query).unwrap(), [1]);
        assert!(index.set_recorded(0, true).unwrap());
        assert_eq!(index.select(&query).unwrap(), [0, 1]);
        assert!(index.set_recorded(1, false).unwrap());
        assert_eq!(index.select(&query).unwrap(), [0]);
        query.player = "nobody";
        assert!(index.select(&query).unwrap().is_empty());
    }

    #[test]
    fn cached_results_ignore_page_order_and_never_reuse_a_different_viewer() {
        let index = SearchIndex::build(&[entry(1, ""), entry(2, "")]).unwrap();
        let mut f = Filters {
            outcome: 1,
            viewer: A,
            ..Default::default()
        };
        let mut ids = index.select(&f).unwrap();
        assert_eq!(ids, [0]);
        ids.clear();
        assert_eq!(index.select(&f).unwrap(), [0]);
        f.viewer = B;
        assert_eq!(index.select(&f).unwrap(), [1]);
        assert!(!format!("{index:?}").contains(B));
        f.outcome = 2;
        assert_eq!(index.select(&f).unwrap(), [0]);
        f.viewer = "";
        assert!(index.select(&f).is_err());
        assert_eq!(index.select(&Filters::default()).unwrap(), [0, 1]);
    }

    #[test]
    fn favorite_edits_update_the_active_filter_without_a_rescan() {
        let row = entry(1, "2026-12-07 23:59:59");
        let index = SearchIndex::build(&[row.clone(), row]).unwrap();
        let filters = Filters {
            favorites: true,
            ..Default::default()
        };
        assert!(index.set_favorite(1, true).unwrap());
        assert_eq!(index.select(&filters).unwrap(), [1]);
        assert!(!index.set_favorite(2, true).unwrap());
        assert!(index.set_favorite(1, false).unwrap());
        assert!(index.select(&filters).unwrap().is_empty());
        assert_eq!(index.select(&Filters::default()).unwrap(), [0, 1]);
    }

    #[test]
    fn combined_filters_on_opposite_sides_and_profile_links() {
        let mut first = entry(1, "2026-12-07 23:59:59");
        let second = first.clone();
        first.meta.favorite = true;
        let index = SearchIndex::build(&[first, second]).unwrap();
        let mut f = Filters {
            player: "АЛЕНА",
            fighter: "spec ops",
            favorites: true,
            from: "07.12.2026",
            ..Default::default()
        };
        assert_eq!(index.select(&f).unwrap(), [0]);
        f.favorites = false;
        f.fighter = "Kano";
        for query in [
            "Two",
            "76561197",
            B,
            "https://steamcommunity.com/profiles/76561197960265730/",
        ] {
            f.player = query;
            assert_eq!(index.select(&f).unwrap(), [0, 1]);
        }
        f.player = "' OR 1=1 --";
        assert!(index.select(&f).unwrap().is_empty());
    }

    #[test]
    fn local_profiles_do_not_create_steam_matches_or_suggestions() {
        let mut local = entry(1, "");
        local.match_data =
            Some(MatchData::parse(&[1, 1, 0, 0, 1, 0, 1, 0, 255, 255, 0, 0]).unwrap());
        local.aliases.push((A.into(), "Alias".into()));
        let index = SearchIndex::build(&[local]).unwrap();
        for player in [A, "Алёна", "Alias"] {
            assert!(index.players(player).next().is_none());
            assert!(
                index
                    .select(&Filters {
                        player,
                        ..Default::default()
                    })
                    .unwrap()
                    .is_empty()
            );
        }
        let mut f = Filters {
            viewer: A,
            outcome: 1,
            ..Default::default()
        };
        assert!(index.select(&f).unwrap().is_empty());
        f.perspective = 1;
        assert_eq!(index.select(&f).unwrap(), [0]);
    }

    #[test]
    fn relative_outcomes_require_unique_identity() {
        let mut matches: Vec<_> = (0..=4).map(|code| entry(code, "")).collect();
        let mut ambiguous = entry(1, "");
        ambiguous.meta.players[0] = ambiguous.meta.players[1].clone();
        matches.push(ambiguous);
        let index = SearchIndex::build(&matches).unwrap();
        let mut f = Filters {
            viewer: B,
            outcome: 2,
            ..Default::default()
        };
        assert_eq!(index.select(&f).unwrap(), [1]);
        f.viewer = A;
        assert_eq!(index.select(&f).unwrap(), [2]);
        f.viewer = "";
        assert!(index.select(&f).is_err());
        f.perspective = 2;
        assert_eq!(index.select(&f).unwrap(), [1, 5]);
        f.perspective = 3;
        assert!(index.select(&f).is_err());
        f.player = "Two";
        assert_eq!(index.select(&f).unwrap(), [1]);
        f.outcome = 1;
        assert_eq!(index.select(&f).unwrap(), [2]);
        f.player = "";
        for (code, id) in [(3, 3), (4, 4), (5, 0)] {
            f.outcome = code;
            assert_eq!(index.select(&f).unwrap(), [id]);
        }
    }
}
