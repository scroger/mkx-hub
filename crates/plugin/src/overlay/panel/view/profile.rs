use super::*;
use mkx_ipc::profile::Score;

// All right-aligned profile controls share the account column.
const INSET: f32 = 2. * PROFILE_INSET as f32;
pub(super) const FILTER_LEFT: f32 = 36. + INSET;
const FIELD_STEP: f32 = (1928. - 2. * INSET - RESET_WIDTH) / 3.;
const FIELD_WIDTH: f32 = FIELD_STEP - INSET;

pub(super) const RAIL_WIDTH: f32 = 430.;
pub(super) const RAIL_LEFT: f32 = 1964. - RAIL_WIDTH;

// Same thresholds as ProfileHome. Keep the existing ten positions unless
// "Quitality" needs more room. Even ten such matches fit in two rows of five.
const LONG_RESULT: f32 = 2. * RESULT_LONG as f32;

pub(super) fn recent_slot(results: &[mkx_ipc::profile::Recent]) -> Option<f32> {
    let count = results
        .iter()
        .filter(|r| r.score == mkx_ipc::overlay::QUITALITY)
        .count() as f32;
    let narrow = (860. - count * LONG_RESULT) / (10. - count).max(1.);
    (narrow >= 2. * RESULT_SHORT as f32).then_some(narrow)
}

pub(super) fn recent_rects(
    results: &[mkx_ipc::profile::Recent],
    top: f32,
) -> impl Iterator<Item = Rect> + '_ {
    let slot = recent_slot(results);
    let mut left = 94.;
    results.iter().enumerate().map(move |(i, r)| {
        if let Some(narrow) = slot {
            let width = if r.score == mkx_ipc::overlay::QUITALITY {
                LONG_RESULT
            } else {
                narrow
            };
            let x = left;
            left += width + 7.;
            [x, top + 346., width, 54.]
        } else {
            let y = top + 338. + (i / 5) as f32 * 36.;
            [94. + (i % 5) as f32 * 186., y, 179., 32.]
        }
    })
}

impl View {
    pub(super) fn section(&self) -> u8 {
        if let Some(d) = &self.duel {
            if d.matrix_page().is_some() { 4 } else { 3 }
        } else if self.boards {
            7
        } else if let Some(q) = self.roster {
            match q.source {
                5 => 2,
                1..=3 => 6,
                _ => 1,
            }
        } else if self.sets_open {
            5
        } else {
            0
        }
    }

    pub(super) fn profile_header(&self, c: &mut Canvas) {
        use Target::*;
        let p = &self.profile;
        let fonts = c.ui.fonts().fonts();
        c.rect([36., 112., 1928., 154.], ROW_ALT);
        if let Some(&slot) = c.slots.get(mkx_archive::art::random_slot() as usize + 4)
            && slot > 0
        {
            c.list.with_clip_rect([36., 112.], [1964., 266.], || {
                c.list
                    .add_image(TextureId::new(slot), [36., 93.], [1964., 285.])
                    .build();
            });
            let shade = ImColor32::from_rgba(12, 13, 16, 74);
            c.list
                .add_rect([36., 112.], [1964., 266.], shade)
                .filled(true)
                .build();
        }
        c.frame([36., 112., 1928., 154.], STAT_DIVIDER);
        c.profile_portrait(
            p.avatar,
            p.top.first().map_or(0, |f| f.variation),
            [58., 125., 128., 128.],
            0,
        );
        {
            let _title = c.ui.push_font(fonts[5]);
            c.text([210., 131., 486., 64.], &p.name, TEXT, false);
        }
        c.status(p, 218., 219., 466.);
        for (i, f) in p.top.iter().enumerate() {
            let x = RAIL_LEFT - 405. * (2. - i as f32);
            let area = [x - 4., 132., 394., 114.];
            c.hits.push((area, Featured(i)));
            if c.focus == Some(Featured(i)) {
                c.rect(area, ROW_SELECTED);
            }
            c.rect([x - 16., 142., 2., 94.], STAT_DIVIDER);
            c.profile_portrait(f.portrait, f.variation, [x, 137., 104., 104.], i + 1);
            c.text([x + 118., 144., 274., 44.], &f.name, TEXT, false);
            if let Some(label) = p.variations.get(i) {
                let _small = c.ui.push_font(fonts[2]);
                c.text([x + 118., 189., 274., 46.], label, SECONDARY, false);
            }
        }
        let active = self.section();
        c.button(
            [36., 280., 414., 56.],
            LauncherStats,
            c.t("Статистика лаунчера", "Launcher stats"),
            active < 6,
        );
        c.button(
            [462., 280., 342., 56.],
            MkxStats,
            c.t("Статистика MKX", "MKX stats"),
            active >= 6,
        );
        if active >= 6 {
            if active == 6 {
                c.button(
                    [RAIL_LEFT, 280., RAIL_WIDTH, 56.],
                    ChooseMode,
                    Self::mode_label(c, self.profile_mode),
                    false,
                );
                let x = RAIL_LEFT + RAIL_WIDTH - 30.;
                for dx in [-9., 9.] {
                    c.list
                        .add_line([x + dx, 304.], [x, 313.], color(SECONDARY))
                        .thickness(2.)
                        .build();
                }
                let _small = c.ui.push_font(fonts[2]);
                let caption = format!("{}  {}", c.t("Сохранение MKX", "MKX save"), p.mkx_note);
                let width = (c.ui.calc_text_size(&caption)[0] + 6.).min(1080.);
                c.text(
                    [1964. - width, 354., width, 54.],
                    &caption,
                    SECONDARY,
                    false,
                );
            }
            c.button(
                [36., 354., 342., 56.],
                Section(6),
                c.t("Персонажи", "Fighters"),
                active == 6,
            );
            c.button(
                [390., 354., 430., 56.],
                Section(7),
                c.t("Таблицы Steam", "Steam leaderboards"),
                active == 7,
            );
        } else {
            let t = &p.trend;
            let name = if t.preset == 6 {
                format!("{} – {}", t.from, t.until)
            } else {
                period_labels(c.english)[usize::from(t.preset)].to_owned()
            };
            c.button(
                [RAIL_LEFT, 280., RAIL_WIDTH, 56.],
                ChoosePeriod,
                &format!("{name}  ›"),
                self.choosing_period,
            );
            let mut left = 36.;
            for (i, label) in [
                c.t("Обзор", "Overview"),
                c.t("Персонажи", "Fighters"),
                c.t("Соперники", "Opponents"),
                c.t("Матчапы", "Matchups"),
                c.t("Матрица", "Matrix"),
                c.t("Сеты", "Sets"),
            ]
            .into_iter()
            .enumerate()
            {
                let width = c.ui.calc_text_size(label)[0].ceil() + 56.;
                c.button(
                    [left, 354., width, 56.],
                    Section(i as u8),
                    label,
                    i == usize::from(active),
                );
                left += width + 10.;
            }
        }
        c.rect([36., 410., 1928., 2.], STAT_DIVIDER);
    }
    fn mode_label(c: &Canvas, i: usize) -> &'static str {
        match i {
            0 => c.t("Онлайн", "Online"),
            1 => c.t("Офлайн", "Offline"),
            _ => c.t("Все матчи", "All matches"),
        }
    }
    pub(super) fn modes_layout(&self, c: &mut Canvas) {
        c.hits.clear();
        let popup = [1482., 344., 482., 236.];
        c.rect(popup, PANEL);
        c.frame(popup, STAT_DIVIDER);
        for i in 0..3 {
            c.button(
                [popup[0] + 10., 354. + 74. * i as f32, popup[2] - 20., 68.],
                Target::ProfileMode(i),
                Self::mode_label(c, i),
                self.profile_mode == i,
            );
        }
    }
    pub(super) fn profile_layout(&self, c: &mut Canvas) {
        let p = &self.profile;
        let fonts = c.ui.fonts().fonts();
        if p.position == 0 {
            c.profile_portrait(
                mkx_archive::art::random_slot(),
                0,
                [
                    1000. - EMPTY_AVATAR as f32,
                    if p.count == 0 { 292. } else { 345. },
                    2. * EMPTY_AVATAR as f32,
                    2. * EMPTY_AVATAR as f32,
                ],
                0,
            );
            if p.count == 0 && !p.loading {
                let _title = c.ui.push_font(fonts[5]);
                c.text(
                    [36., 540., 1928., 76.],
                    if p.unavailable {
                        c.t("Профили недоступны", "Profiles unavailable")
                    } else {
                        c.t("Первый профиль", "First profile")
                    },
                    TEXT,
                    true,
                );
            }
            let _body = c.ui.push_font(fonts[1]);
            let message = if p.loading || p.unavailable {
                p.message.as_str()
            } else if p.count == 0 {
                c.t(
                    "Профиль появится, когда MKX подтвердит ваш аккаунт Steam.",
                    "Your profile will appear when MKX confirms your Steam account.",
                )
            } else if self.passive {
                c.t(
                    "Выбрать профиль можно в меню игры.",
                    "Choose a profile from the game menu.",
                )
            } else {
                c.t(
                    "Выберите сохранённый профиль для просмотра статистики.",
                    "Choose a saved profile to view its stats.",
                )
            };
            c.text([36., 624., 1928., 80.], message, SECONDARY, true);
            if !p.loading {
                if self.passive {
                    c.button(
                        [825., 732., 350., 74.],
                        Target::Tab(0),
                        c.t("История матчей", "Match history"),
                        false,
                    );
                } else if p.count > 0 {
                    c.button(
                        [832., 732., 336., 74.],
                        Target::OpenAccounts,
                        c.t("Выбрать профиль", "Choose profile"),
                        false,
                    );
                } else {
                    c.button(
                        [916., 732., 168., 74.],
                        Target::ToGameTab,
                        c.t("К игре", "Game"),
                        false,
                    );
                }
            }
            return;
        }
        if !self.boards {
            self.trend_layout(c);
            return;
        }
        let metrics = [
            c.t("Матчи", "Matches"),
            c.t("Победы", "Wins"),
            c.t("Поражения", "Losses"),
            c.t("% побед", "Win rate"),
        ];
        fn values(s: &Score) -> [&str; 4] {
            [
                s.played.as_str(),
                s.wins.as_str(),
                s.losses.as_str(),
                s.rate.as_str(),
            ]
        }
        let _small = c.ui.push_font(fonts[2]);

        let line =
            |i: usize, name: &str, items: [&str; 4], best: &str, rank: &str, updated: &str| {
                let y = 430. + 86. * i as f32;
                let ink = if i == 0 { METADATA } else { TEXT };
                c.rect(
                    [36., y, 1928., 84.],
                    if i == 0 {
                        TABLE_TITLE
                    } else if i.is_multiple_of(2) {
                        PANEL
                    } else {
                        TABLE_DARK
                    },
                );
                c.rect([36., y + 84., 1928., 2.], TABLE_LINE);
                c.text([64., y, 492., 84.], name, ink, false);
                for (j, text) in items.into_iter().chain([best, rank]).enumerate() {
                    c.text(
                        [556. + 184. * j as f32, y, 184., 84.],
                        text,
                        match (i, j, text) {
                            (0, _, _) | (_, _, "—") => ink,
                            (_, 1, _) => STAT_WIN,
                            (_, 2, _) => STAT_LOSS,
                            (_, 3, _) => STAT_RATE,
                            _ => ink,
                        },
                        true,
                    );
                }
                c.text([1660., y, 288., 84.], updated, METADATA, true);
            };
        line(
            0,
            c.t("Режим", "Mode"),
            metrics,
            c.t("Лучшая серия", "Best streak"),
            c.t("Место", "Rank"),
            c.t("Обновлено", "Updated"),
        );
        for (i, m) in p.modes.iter().enumerate() {
            line(
                i + 1,
                &m.name,
                values(&m.score),
                &m.best,
                &m.rank,
                &m.updated,
            );
        }
    }
}

impl Canvas<'_, '_> {
    fn opponent_label(&self, rect: Rect, row: &mkx_ipc::profile::RosterRow) {
        let name = &row.fighter.name;
        let id = row.opponent_id();
        if id.is_empty() {
            self.text(rect, name, TEXT, false);
            return;
        }
        let [x, y, w, h] = rect;
        self.text([x, y, w, h * 0.52], name, TEXT, false);
        let _small = self.ui.push_font(self.ui.fonts().fonts()[2]);
        self.text([x, y + h * 0.52, w, h * 0.45], id, STAT_RATE, false);
    }

    fn score_background(&self, [x, y, w, h]: Rect) {
        let start = color(OVERVIEW_TINT);
        let end = color(PANEL);
        self.list
            .add_rect_filled_multicolor([x, y], [x + w, y + h], start, end, end, start);
        self.frame([x, y, w, h], STAT_DIVIDER);
    }

    pub(super) fn score_panel(&self, s: &Score, top: f32, height: f32) {
        let area = [36., top, 1928., height];
        self.score_background(area);
        let y = top + (height - 102.) / 2.;
        let base = s.rate_caption(self.english);
        let fonts = self.ui.fonts().fonts();
        let _small = self.ui.push_font(fonts[2]);
        for (i, (title, value, ink)) in [
            (self.t("Матчи", "Matches"), &s.played, TEXT),
            (self.t("Победы", "Wins"), &s.wins, STAT_WIN),
            (self.t("Поражения", "Losses"), &s.losses, STAT_LOSS),
            (
                base.as_deref()
                    .unwrap_or_else(|| self.t("Процент побед", "Win rate")),
                &s.rate,
                STAT_RATE,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 36. + 482. * i as f32;
            if i > 0 {
                self.rect([x, top + 14., 2., height - 28.], STAT_DIVIDER);
            }
            self.text([x + INSET, y, 410., 42.], title, SECONDARY, false);
            self.stat_number([x + INSET, y + 37., 410., 60.], value, ink);
        }
    }

    pub(super) fn frame(&self, [x, y, w, h]: Rect, ink: Color) {
        self.list
            .add_rect([x, y], [x + w, y + h], color(ink))
            .thickness(2.)
            .build();
    }
    fn status(&self, p: &mkx_ipc::profile::Profile, x: f32, y: f32, width: f32) {
        let ink = if p.playing {
            STAT_WIN
        } else if p.steam_active {
            PROFILE_STEAM
        } else if p.other {
            STAT_RATE
        } else {
            METADATA
        };
        self.list
            .add_circle([x, y], 8., color(ink))
            .filled(p.playing || p.steam_active)
            .thickness(2.)
            .build();
        let _small = self.ui.push_font(self.ui.fonts().fonts()[2]);
        self.text(
            [x + 20., y - 22., width - 20., 44.],
            &p.status,
            SECONDARY,
            false,
        );
    }
    pub(super) fn link(&mut self, r: Rect, t: Target, label: &str, highlight: bool) {
        self.hits.push((r, t));
        let focused = self.focus == Some(t);
        if focused {
            self.rect(r, ROW_HOVER);
        }
        self.text(
            r,
            label,
            if highlight || focused {
                STAT_RATE
            } else {
                SECONDARY
            },
            true,
        );
    }

    pub(super) fn profile_portrait(
        &self,
        id: i32,
        variation: i32,
        [x, y, w, h]: Rect,
        place: usize,
    ) {
        if self.slots.get(id as usize).copied().unwrap_or(0) == 0 {
            self.rect([x, y, w, h], CONTROL);
            let _font = self
                .ui
                .push_font(self.ui.fonts().fonts()[if w >= 80. { 3 } else { 0 }]);
            self.text(
                [x, y, w, if place > 0 { h - 36. } else { h }],
                "?",
                TEXT,
                true,
            );
            self.frame([x, y, w, h], PORTRAIT_EDGE);
        } else {
            self.portrait(id, variation, x, y, w, false);
        }
        if place != 0 {
            self.list
                .add_rect(
                    [x + w - 54., y + h - 36.],
                    [x + w, y + h],
                    ImColor32::from_rgba(10, 11, 14, 210),
                )
                .filled(true)
                .build();
            self.text(
                [x + w - 54., y + h - 36., 54., 36.],
                &format!("#{place}"),
                TEXT,
                true,
            );
        }
    }
}

impl View {
    pub(super) fn account_layout(&self, c: &mut Canvas) {
        use Target::*;
        c.hits.clear();
        let p = &self.profile;
        let fonts = c.ui.fonts().fonts();
        let more = p.count > p.accounts.len();
        let start = 184.;
        let end = start + 112. * p.accounts.len() as f32;
        let area = [
            1328.,
            112.,
            636.,
            end + 8. - 112. + if more { 86. } else { 0. },
        ];
        c.rect(area, PANEL);
        c.frame(area, STAT_DIVIDER);
        {
            let _small = c.ui.push_font(fonts[2]);
            c.text(
                [1348., 128., 596., 44.],
                c.t("ПРОФИЛИ STEAM", "STEAM PROFILES"),
                STAT_RATE,
                false,
            );
        }
        for (i, user) in p.accounts.iter().enumerate() {
            let y = start + 112. * i as f32;
            let rect = [1348., y, 596., 100.];
            let t = ProfileStep(i as i8 + 2);
            c.hits.push((rect, t));
            c.rect(
                rect,
                if c.focus == Some(t) {
                    ROW_SELECTED
                } else if user.selected {
                    SELECTED_CONTROL
                } else {
                    CONTROL
                },
            );
            c.frame(
                rect,
                if user.selected {
                    STAT_RATE
                } else {
                    STAT_DIVIDER
                },
            );
            c.profile_portrait(
                if user.selected {
                    p.avatar
                } else {
                    mkx_archive::art::random_slot()
                },
                0,
                [
                    1348. + 2. * ACCOUNT_INSET as f32,
                    y + 2. * ACCOUNT_INSET as f32,
                    80.,
                    80.,
                ],
                0,
            );
            c.text([1456., y + 6., 434., 44.], &user.name, TEXT, false);
            let _small = c.ui.push_font(fonts[2]);
            c.text([1456., y + 49., 434., 42.], &user.status, SECONDARY, false);
            if user.selected {
                for (a, b) in [
                    ([1892., y + 50.], [1902., y + 60.]),
                    ([1902., y + 60.], [1922., y + 36.]),
                ] {
                    c.list
                        .add_line(a, b, color(STAT_RATE))
                        .thickness(3.)
                        .build();
                }
            }
        }
        if more {
            c.button([1348., end, 292., 68.], ProfileStep(-1), "‹", false);
            c.button([1652., end, 292., 68.], ProfileStep(1), "›", false);
        }
    }

    fn home_height(&self) -> f32 {
        if self.profile.position > 0 && !self.profile.recent.is_empty() {
            574.
        } else {
            1044.
        }
    }

    pub(super) fn highlight_home(&self) -> bool {
        use Target::*;
        if self.help || self.card.is_some() || self.account_menu || self.binding.is_some() {
            return false;
        }
        if let Some([x, y]) = self.pointer {
            return contains([36., 116., 1928., self.home_height()], x, y);
        }
        matches!(
            self.focus,
            Some(Resume | Recent(_) | Featured(_) | FullProfile)
        )
    }

    pub(super) fn home_layout(&self, c: &mut Canvas) {
        use Target::*;
        let p = &self.profile;
        let active = p.position > 0;
        let full = active && !p.recent.is_empty();
        let top = if full { 128. } else { 310. };
        let center = if !p.top.is_empty()
            && c.slots
                .get(mkx_archive::art::random_slot() as usize + 2)
                .is_some_and(|s| *s > 0)
        {
            1580.
        } else if active {
            1508.
        } else {
            1000.
        };
        let dragon = mkx_archive::art::random_slot() + 1;
        let height = self.home_height();
        c.rect([36., 116., 1928., height], [0, 0, 0]);
        if let Some(&slot) = c.slots.get(dragon as usize + 2)
            && slot > 0
        {
            c.list
                .with_clip_rect([36., 116.], [1964., 116. + height], || {
                    let image = |id| {
                        c.list
                            .add_image(TextureId::new(id), [36., 116.], [1964., 1200.5])
                    };
                    if c.light < 1.
                        && let Some(&dark) = c.slots.get(dragon as usize + 4)
                        && dark > 0
                    {
                        image(dark).build();
                    }
                    if c.light > 0. {
                        image(slot)
                            .col(ImColor32::from_rgba(
                                255,
                                255,
                                255,
                                (c.light * 255.).round() as u8,
                            ))
                            .build();
                    }
                });
        }
        if let Some(&title) = c.slots.get(dragon as usize + 1)
            && title > 0
        {
            let size = if active {
                HOME_MARK as f32 * 1.83
            } else {
                332.
            };
            c.image(dragon, center - size * 0.5, top + 300. - size, size);
            c.list
                .add_image(
                    TextureId::new(title),
                    [center - 344., top + 334.],
                    [center + 344., top + 405.],
                )
                .build();
        } else {
            c.text(
                [
                    center - 400.,
                    top + if full { 170. } else { 240. },
                    800.,
                    80.,
                ],
                "MORTAL KOMBAT X",
                TEXT,
                true,
            );
        }
        let fonts = c.ui.fonts().fonts();
        if active {
            let card_height = if full { 550. } else { 642. };
            c.rect([66., top, 990., card_height], STAT_DIVIDER);
            c.rect([68., top + 2., 986., card_height - 4.], ROW_ALT);
            c.profile_portrait(
                p.avatar,
                p.top.first().map_or(0, |f| f.variation),
                [
                    94.,
                    top + 28.,
                    HOME_AVATAR as f32 * 2.,
                    HOME_AVATAR as f32 * 2.,
                ],
                0,
            );
            {
                let _title = c.ui.push_font(fonts[5]);
                c.text([282., top + 52., 730., 62.], &p.name, TEXT, false);
            }
            c.status(p, 290., top + 142., 706.);
            if full {
                let score = &p.local;
                let caption = score.short_rate_caption(c.english);
                for (i, (name, val, ink)) in [
                    (c.t("Матчи", "Matches"), &score.played, TEXT),
                    (c.t("Победы", "Wins"), &score.wins, STAT_WIN),
                    (c.t("Поражения", "Losses"), &score.losses, STAT_LOSS),
                    (
                        caption
                            .as_deref()
                            .unwrap_or_else(|| c.t("% побед", "Win rate")),
                        &score.rate,
                        STAT_RATE,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = 94. + 232. * i as f32;
                    if i > 0 {
                        c.rect([x - 14., top + 200., 2., 90.], STAT_DIVIDER);
                    }
                    let _small = c.ui.push_font(fonts[2]);
                    c.text([x, top + 192., 227., 48.], name, SECONDARY, false);
                    c.stat_number([x, top + 230., 227., 68.], val, ink);
                }
                c.text(
                    [94., top + 292., 498., 44.],
                    c.t("Последние результаты", "Latest results"),
                    TEXT,
                    false,
                );
                let _small = c.ui.push_font(fonts[2]);
                let caption = c.t("Сначала новые", "Newest first");
                let w = c.ui.calc_text_size(caption)[0].ceil() + 4.;
                c.text([1017. - w, top + 292., w, 44.], caption, SECONDARY, false);
                let positions = recent_rects(&p.recent, top);
                for (i, (r, rect)) in p.recent.iter().zip(positions).enumerate() {
                    if i < self.samples.len() {
                        c.hits.push((rect, Recent(i)));
                    }
                    let (fill, edge) = match r.result {
                        1 => (RESULT_WIN_FILL, RESULT_WIN_BORDER),
                        -1 => (RESULT_LOSS_FILL, RESULT_LOSS_BORDER),
                        _ => (CONTROL, STAT_DIVIDER),
                    };
                    let focused = c.focus == Some(Recent(i));
                    c.rect(rect, if focused { ROW_SELECTED } else { fill });
                    c.frame(rect, edge);
                    let mut label = rect;
                    if label[3] == 32. {
                        // Reserve space below the baseline for descenders on the two-row strip.
                        label[1] -= 2.;
                    }
                    let ink = if focused && r.result < 0 {
                        STAT_LOSS
                    } else {
                        score_ink(r.result)
                    };
                    c.text(label, &r.score, ink, true);
                }
                if let Some(Recent(i) | LatestRow(i)) = self.focus
                    && let Some(r) = p.recent.get(i)
                {
                    c.text([94., top + 406., 922., 38.], &r.label, SECONDARY, false);
                }
            } else {
                let _title = c.ui.push_font(fonts[3]);
                c.text(
                    [94., top + 234., 948., 68.],
                    if p.local.played == "—" {
                        c.t("Не удалось показать статистику", "Stats unavailable")
                    } else {
                        c.t("Матчей пока нет", "No matches yet")
                    },
                    TEXT,
                    false,
                );
                drop(_title);
                c.text(
                    [94., top + 304., 948., 80.],
                    &p.local_note,
                    SECONDARY,
                    false,
                );
            }
            for (i, f) in p.top.iter().enumerate() {
                let rect = [94. + 116. * i as f32, top + card_height - 104., 76., 76.];
                c.hits.push((rect, Featured(i)));
                c.profile_portrait(f.portrait, f.variation, rect, i + 1);
            }
            c.button(
                [642., top + card_height - 103., 380., 74.],
                FullProfile,
                c.t("Вся статистика ›", "Full stats ›"),
                false,
            );
        }
        c.button(
            [
                center - 236.,
                top + if c.slots.get(dragon as usize + 1).is_some_and(|s| *s > 0) {
                    if full { 428. } else { 444. }
                } else if full {
                    284.
                } else {
                    348.
                },
                472.,
                88.,
            ],
            Resume,
            c.t("Вернуться в игру", "Resume game"),
            true,
        );
        if !full {
            return;
        }
        c.text(
            [36., 686., 920., 48.],
            c.t("Последние матчи", "Latest matches"),
            TEXT,
            false,
        );
        let _body = c.ui.push_font(fonts[1]);
        let label = c.t("История матчей ›", "Match History ›");
        let w = c.ui.calc_text_size(label)[0].ceil();
        let x = 1964. - w;
        c.hits.push(([x, 686., w, 48.], History));
        let ink = if c.focus == Some(History) {
            ACCENT
        } else {
            STAT_RATE
        };
        c.text([x, 686., w, 48.], label, ink, true);
        if c.focus == Some(History) {
            c.rect([x, 730., w, 2.], ink);
        }
        if !p.loading {
            let start = self.home_start;
            let end = (start + HOME_ROWS).min(self.samples.len());
            if end > start {
                let _small = c.ui.push_font(fonts[2]);
                let range = if end == start + 1 {
                    format!("{} / {}", end, self.samples.len())
                } else {
                    format!("{}–{} / {}", start + 1, end, self.samples.len())
                };
                c.text([x - 264., 686., 176., 48.], &range, SECONDARY, true);
                if start > 0 {
                    c.button([x - 326., 686., 56., 48.], PreviewScroll(false), "‹", false);
                }
                if end < self.samples.len() {
                    c.button([x - 82., 686., 56., 48.], PreviewScroll(true), "›", false);
                }
            }
            self.list_rows(c, true);
        }
    }
}

fn score_ink(result: i8) -> Color {
    match result {
        1 => WIN,
        -1 => LOSS,
        _ => SECONDARY,
    }
}

fn period_labels(english: bool) -> [&'static str; 7] {
    if english {
        [
            "All time",
            "Today",
            "7 days",
            "30 days",
            "90 days",
            "100 matches",
            "Date range",
        ]
    } else {
        [
            "Всё время",
            "Сегодня",
            "7 дней",
            "30 дней",
            "90 дней",
            "100 матчей",
            "Выбрать даты",
        ]
    }
}

impl View {
    pub(super) fn periods(&self, c: &mut Canvas, top: f32) -> f32 {
        use Target::*;
        let t = &self.profile.trend;
        let labels = period_labels(c.english);
        let step = 1940. / 7.;
        for (i, label) in labels.iter().enumerate() {
            c.button(
                [36. + step * i as f32, top, step - 12., 68.],
                Period(i as u8),
                label,
                if self.custom {
                    i == 6
                } else {
                    usize::from(t.preset) == i
                },
            );
        }
        let mut y = top + 90.;
        if self.custom {
            for (i, s) in self.dates.iter().enumerate() {
                let field = i as u8 + 4;
                let active = self.edit == Some(field);
                let label = if i == 0 {
                    c.t("С", "From")
                } else {
                    c.t("По", "To")
                };
                let value = if s.is_empty() && !active {
                    c.t("ДД.ММ.ГГГГ", "DD.MM.YYYY")
                } else {
                    s
                };
                c.button(
                    [36. + i as f32 * 746., y, 730., 68.],
                    Edit(field),
                    &format!("{label}   {value}{}", if active { "|" } else { "" }),
                    active,
                );
            }
            c.button(
                [1528., y, 436., 68.],
                ApplyDates,
                c.t("Применить", "Apply"),
                false,
            );
            y += 90.;
        }
        y
    }
    fn sample_layout(&self, c: &mut Canvas) {
        use Target::*;
        if self.samples.is_empty() || self.profile.loading {
            return;
        }
        self.list_rows(c, true);
        let count = self.sample_count();
        let a = self.sample_start;
        let b = (a + count).min(self.samples.len());
        let _small = c.ui.push_font(c.ui.fonts().fonts()[2]);
        c.text(
            [
                if self.duel.as_ref().is_some_and(DuelQuery::nested) {
                    244.
                } else {
                    36.
                },
                1108.,
                500.,
                64.,
            ],
            if self.sets_open {
                c.t("До 10 последних сетов", "Up to 10 recent sets")
            } else {
                c.t("До 10 последних матчей", "Up to 10 recent matches")
            },
            SECONDARY,
            false,
        );
        if a > 0 {
            c.button([760., 1108., 84., 64.], PreviewScroll(false), "‹", false);
        }
        c.text(
            [856., 1108., 288., 64.],
            &format!("{}–{} / {}", a + 1, b, self.samples.len()),
            TEXT,
            true,
        );
        if b < self.samples.len() {
            c.button([1156., 1108., 84., 64.], PreviewScroll(true), "›", false);
        }
    }
    fn profile_panels(&self, c: &mut Canvas, filters: bool, allow_summary: bool) {
        c.panel_toggle(
            [1756., 424., 208., 60.],
            Target::ProfilePanel,
            filters,
            allow_summary,
        );
        if filters {
            let panel = [36., 496., 1928., 102.];
            c.rect(panel, PANEL);
            c.frame(panel, STAT_DIVIDER);
        }
    }
    pub(super) fn sets_layout(&self, c: &mut Canvas) {
        let t = &self.profile.trend;
        let fonts = c.ui.fonts().fonts();
        let _body = c.ui.push_font(fonts[1]);
        let step = if t.sets.iter().skip(4).any(|s| s.value != "0") {
            6
        } else {
            4
        };
        let show = mkx_ipc::profile::SETS;
        let available = !self.profile.loading && t.metric(show).is_some_and(|m| m.enabled);
        self.profile_panels(c, self.profile_filters, true);
        let title = if self.profile_filters || self.set_search.is_empty() {
            c.t("Сеты за выбранный период", "Sets in this period")
        } else {
            &self.set_search
        };
        c.text(
            [FILTER_LEFT, 424., 1680. - INSET, 60.],
            title,
            SECONDARY,
            false,
        );
        if self.profile_filters {
            self.scope_field(
                c,
                8,
                [FILTER_LEFT, 512., 1928. - RESET_WIDTH - 3. * INSET, 68.],
            );
            c.filter_reset(
                1964. - INSET,
                512.,
                68.,
                Target::ResetSets,
                !self.set_search.is_empty() || !self.set_key.is_empty(),
            );
        }
        if !available {
            let note = if self.profile.loading {
                c.t("Считаем результаты…", "Loading results…")
            } else if !self.set_search.is_empty() {
                c.t("Нет сетов с этим соперником", "No sets with this opponent")
            } else if t.sets.is_empty() && !t.note.is_empty() {
                &t.note
            } else {
                c.t("За выбранный период сетов нет.", "No sets in this period.")
            };
            c.text([36., 700., 1928., 112.], note, SECONDARY, true);
            return;
        }
        if !self.profile_filters {
            let area = [36., 496., 1928., 102.];
            c.score_background(area);
            let width = 1928. / step as f32;
            for (i, m) in t.sets.iter().take(step).enumerate() {
                let x = 36. + width * i as f32;
                if i > 0 {
                    c.rect([x, 510., 2., 74.], STAT_DIVIDER);
                }
                let _small = c.ui.push_font(fonts[2]);
                c.text(
                    [x + INSET, 496., width - INSET - 12., 40.],
                    &m.title,
                    SECONDARY,
                    false,
                );
                c.stat_number(
                    [x + INSET, 533., width - INSET - 12., 56.],
                    &m.value,
                    [TEXT, STAT_WIN, STAT_LOSS, STAT_RATE, TEXT, TEXT][i],
                );
            }
        }
        c.button(
            [RAIL_LEFT, 1108., RAIL_WIDTH, 64.],
            Target::Metric(show),
            c.t("Показать все сеты", "Show all sets"),
            false,
        );
        self.sample_layout(c);
    }
    pub(super) fn trend_layout(&self, c: &mut Canvas) {
        use Target::*;
        let t = &self.profile.trend;
        let fonts = c.ui.fonts().fonts();
        let _body = c.ui.push_font(fonts[1]);
        if !self.profile.loading && t.metric(0).is_none_or(|m| !m.enabled) {
            {
                let _title = c.ui.push_font(fonts[3]);
                c.text(
                    [36., 688., 1928., 68.],
                    if t.totals.is_empty() {
                        c.t("Не удалось показать статистику", "Stats unavailable")
                    } else if t.preset != 0 {
                        c.t("За этот период матчей нет", "No matches in this period")
                    } else {
                        c.t(
                            "Здесь появится ваша статистика",
                            "Your stats will appear here",
                        )
                    },
                    TEXT,
                    true,
                );
            }
            let note = if !t.totals.is_empty() && t.preset != 0 {
                c.t("Выберите другой период.", "Choose a different period.")
            } else {
                &t.note
            };
            c.text([36., 760., 1928., 60.], note, SECONDARY, true);
            if !t.totals.is_empty() && t.preset == 0 {
                c.button(
                    [850., 836., 300., 68.],
                    Resume,
                    c.t("Вернуться в игру", "Resume game"),
                    false,
                );
            }
            return;
        }
        let step = (RAIL_LEFT - 36.) / 6.;
        c.score_background([36., 422., 1928., 112.]);
        for (i, m) in t.totals.iter().enumerate() {
            let key = Metric(i as u8);
            let wide = i >= 7;
            if wide && !m.enabled {
                continue;
            }
            let w = if wide {
                389.
            } else if i == 6 {
                RAIL_WIDTH
            } else {
                step
            };
            let x = 36.
                + if wide {
                    w * (i - 7) as f32
                } else {
                    step * i as f32
                };
            let r = if wide {
                [x, 1028., w - 12., 64.]
            } else {
                [x, 422., w, 112.]
            };
            if m.enabled {
                c.hits.push((r, key));
            }
            if c.focus == Some(key) {
                c.rect(r, ROW_SELECTED);
            } else if wide {
                c.rect(r, PANEL);
            }
            if !wide && i > 0 {
                c.rect([x, 440., 2., 76.], STAT_DIVIDER);
            }
            let _small = c.ui.push_font(fonts[2]);
            if wide {
                c.text(r, &format!("{}  {}", m.title, m.value), SECONDARY, true);
            } else {
                c.text(
                    [x + INSET, 424., w - INSET - 12., 46.],
                    &m.title,
                    SECONDARY,
                    false,
                );
                c.stat_number(
                    [x + INSET, 468., w - INSET - 12., 64.],
                    &m.value,
                    match i {
                        1 => STAT_WIN,
                        2 => STAT_LOSS,
                        3 => STAT_RATE,
                        _ => TEXT,
                    },
                );
            }
        }
        c.frame([36., 422., 1928., 112.], STAT_DIVIDER);
        let bottom = if t.totals.iter().skip(7).any(|m| m.enabled) {
            1014.
        } else {
            1090.
        };
        let chart = [36., 554., 1148., bottom - 554.];
        c.rect(chart, ROW_ALT);
        c.frame(chart, STAT_DIVIDER);
        c.rect([1208., 554., 756., 536.], PANEL);
        {
            let _heading = c.ui.push_font(fonts[3]);
            c.text(
                [62., 562., 668., 60.],
                c.t("Динамика", "Trend"),
                TEXT,
                false,
            );
        }
        c.button(
            [788., 562., 380., 60.],
            Chart(!self.counts),
            if self.counts {
                c.t("Матчи  ›", "Matches  ›")
            } else {
                c.t("% побед  ›", "Win rate  ›")
            },
            false,
        );
        let _small = c.ui.push_font(fonts[2]);
        let plot = t.can_plot(usize::from(!self.counts));
        if !plot {
            c.text(
                [68., 722., 1084., 116.],
                c.t(
                    "Пока мало данных для графика",
                    "Not enough data for a chart yet",
                ),
                TEXT,
                true,
            );
            c.text(
                [68., 812., 1084., 58.],
                c.t(
                    "Нужны результаты за два интервала.",
                    "Results from two intervals are needed.",
                ),
                SECONDARY,
                true,
            );
        } else {
            let n = t.points.len();
            let peak = if self.counts {
                t.points
                    .iter()
                    .map(|m| m[0].value.parse::<usize>().unwrap_or(0))
                    .max()
                    .unwrap_or(0)
            } else {
                100
            };
            let stride = 940. / (n.saturating_sub(1).max(1) as f32);
            let k = usize::from(!self.counts);
            let position = |i: usize, height: u16| {
                let x = if n == 1 {
                    648.
                } else {
                    (172. + i as f32 * stride).round()
                };
                [x, 878. - 224. * f32::from(height) / 1000.]
            };
            // One gradient per interval. Mask the region above the slope before
            // drawing the grid, so steep lines need no pixel strips or extra vertices.
            let mut previous: Option<[f32; 2]> = None;
            for (i, pair) in t
                .points
                .iter()
                .enumerate()
                .filter(|(_, pair)| pair[k].enabled)
            {
                let end = position(i, pair[k].height);
                if let Some(start) = previous {
                    let top = start[1].min(end[1]);
                    if top < 878. {
                        let alpha = (878. - top) * 0.28 / 255.;
                        let tint = color(std::array::from_fn(|j| {
                            (f32::from(ROW_ALT[j]) * (1. - alpha) + f32::from(STAT_RATE[j]) * alpha)
                                .round() as u8
                        }));
                        let bottom = color(ROW_ALT);
                        c.list.add_rect_filled_multicolor(
                            [start[0], top],
                            [end[0], 878.],
                            tint,
                            tint,
                            bottom,
                            bottom,
                        );
                        if start[1] != end[1] {
                            // Cover the antialiased outer edges of the mask at half
                            // scale. Keep the diagonal within the 4 px curve stroke.
                            let (a, b) = if start[1] > end[1] {
                                ([start[0] - 2., start[1]], [end[0], top - 2.])
                            } else {
                                ([start[0], top - 2.], [end[0] + 2., end[1]])
                            };
                            let corner = if start[1] > end[1] { a[0] } else { b[0] };
                            c.list
                                .add_triangle(a, [corner, top - 2.], b, bottom)
                                .filled(true)
                                .build();
                        }
                    }
                }
                previous = Some(end);
            }
            let ticks = peak.clamp(1, 4);
            for j in 0..=ticks {
                let y = 878. - 224. * j as f32 / ticks as f32;
                for x in (156..1138).step_by(14) {
                    c.rect([x as f32, y, 6., 2.], STAT_DIVIDER);
                }
                c.text(
                    [42., y - 20., 108., 40.],
                    &format!(
                        "{}{}",
                        (peak * j + ticks / 2) / ticks,
                        if self.counts { "" } else { "%" }
                    ),
                    METADATA,
                    true,
                );
            }
            let mut last: Option<[f32; 2]> = None;
            let mut focused_point = None;
            for (i, pair) in t.points.iter().enumerate() {
                let m = &pair[k];
                let key = Metric((10 + i * 2 + k) as u8);
                let pos = position(i, m.height);
                let x = pos[0];
                if m.enabled {
                    if let Some(start) = last {
                        c.list
                            .add_line(start, pos, color(STAT_RATE))
                            .thickness(4.)
                            .build();
                    }
                    last = Some(pos);
                    if c.focus == Some(key) {
                        focused_point = Some(pos);
                    } else {
                        c.list
                            .add_circle(pos, 8., color(ACCENT))
                            .filled(true)
                            .build();
                    }
                    let w = stride.min(110.);
                    c.hits.push(([x - w / 2., 640., w, 292.], key));
                }
                if n <= 7 || i % 2 == 0 || i + 1 == n {
                    c.text([x - 70., 891., 140., 42.], &m.title, METADATA, true);
                }
            }
            // Keep both adjacent segments behind the selected marker.
            if let Some(pos) = focused_point {
                c.list
                    .add_circle(pos, 12., color(TEXT))
                    .filled(true)
                    .build();
            }
            let index = self
                .interval
                .filter(|i| *i < n)
                .unwrap_or(n.saturating_sub(1));
            if let Some(pair) = t.points.get(index) {
                let k = usize::from(!self.counts);
                let m = &pair[k];
                c.text([60., 942., 1110., 56.], &m.hint, STAT_RATE, false);
            }
        }
        for (i, v) in self.profile.insights.iter().enumerate() {
            let y = 554. + 134. * i as f32;
            if v.name.is_empty() {
                c.rect([1208., y, 756., 127.], ROW_ALT);
                c.text(
                    [1226., y, 710., 127.],
                    &format!("{}   —", v.title),
                    SECONDARY,
                    false,
                );
                continue;
            }
            let area = [1208., y, 756., 134.];
            c.hits.push((area, Insight(i)));
            if c.focus == Some(Insight(i)) {
                c.rect(area, ROW_SELECTED);
            }
            let mut x = 1226.;
            for &id in &v.portraits {
                if id > 0 {
                    c.profile_portrait(id, 0, [x, y + 21., 84., 84.], 0);
                    x += 94.;
                }
            }
            if v.opponent_id.is_empty() {
                c.text([x, y + 10., 1614. - x, 45.], &v.title, SECONDARY, false);
                c.text([x, y + 58., 1912. - x, 55.], &v.name, TEXT, false);
            } else {
                let _small = c.ui.push_font(fonts[2]);
                c.text([x, y + 4., 1614. - x, 40.], &v.title, SECONDARY, false);
                c.text([x, y + 44., 1614. - x, 42.], &v.name, TEXT, false);
                c.text(
                    [x, y + 86., 1912. - x, 40.],
                    &v.opponent_id,
                    STAT_RATE,
                    false,
                );
            }
            let s = &v.score;
            c.text(
                [1620., y + 6., 150., 54.],
                &format!("{} / {}", s.wins, s.losses),
                SECONDARY,
                true,
            );
            {
                let _rate = c.ui.push_font(fonts[3]);
                c.text([1770., y + 6., 150., 54.], &s.rate, TEXT, true);
            }
            c.text([1916., y, 42., 127.], "›", SECONDARY, true);
        }
        for row in 1..4 {
            c.rect([1226., 552. + 134. * row as f32, 720., 2.], STAT_DIVIDER);
        }
        c.frame([1208., 554., 756., 536.], STAT_DIVIDER);
        let hint = match c.focus {
            Some(Metric(k @ 0..=9)) => t.metric(k).map(|m| m.hint.as_str()),
            _ => None,
        };
        c.text(
            [36., 1106., 1350., 66.],
            hint.unwrap_or_else(|| {
                if !plot {
                    return "";
                }
                if t.note.is_empty() {
                    if self.counts {
                        c.t(
                            "Точка открывает матчи интервала.",
                            "Points open matches in that interval.",
                        )
                    } else {
                        c.t(
                            "Точка открывает матчи с победителем.",
                            "Points open decided matches.",
                        )
                    }
                } else {
                    &t.note
                }
            }),
            SECONDARY,
            false,
        );
        if t.metric(0).is_some_and(|m| m.enabled) {
            c.button(
                [RAIL_LEFT, 1106., RAIL_WIDTH, 66.],
                PeriodHistory,
                c.t("Все матчи за период", "All matches in period"),
                false,
            );
        }
    }
    pub(super) fn roster_layout(&self, c: &mut Canvas) {
        use RosterAction::*;
        use Target::*;
        let fonts = c.ui.fonts().fonts();
        let _body = c.ui.push_font(fonts[1]);
        let Some(data) = self.profile.roster.as_deref() else {
            c.text(
                [36., 450., 1928., 80.],
                c.t("Считаем результаты…", "Loading results…"),
                SECONDARY,
                true,
            );
            return;
        };
        let q = data.query;
        let people = q.source == 5;
        let duel = q.against.is_some();
        let local = q.source == 0 || people;
        let mut y = 422.;
        if (1..=3).contains(&q.source) {
            c.score_panel(&self.profile.mkx[self.profile_mode], 422., 112.);
            let _small = c.ui.push_font(fonts[2]);
            c.text(
                [36., 538., 1928., 44.],
                c.t("Игра считает матчи по бойцам отдельно. Их сумма может отличаться от общего итога.","MKX tracks each fighter separately. Their match counts may not add up to your total."),
                SECONDARY,
                false,
            );
            y = 590.;
        }
        if people {
            let active = self.edit == Some(6);
            let value = if self.opponent_search.is_empty() {
                c.t("Ник или SteamID соперника", "Opponent’s name or Steam ID")
            } else {
                &self.opponent_search
            };
            let input = [36., y, 680., 68.];
            c.rect(input, CONTROL);
            c.frame(input, if active { GOLD } else { STAT_DIVIDER });
            c.hits.push((
                [
                    36.,
                    y,
                    if self.opponent_search.is_empty() {
                        680.
                    } else {
                        612.
                    },
                    68.,
                ],
                Edit(6),
            ));
            let mut shown = value;
            while !shown.is_empty() && c.ui.calc_text_size(shown)[0] > 574. {
                shown = &shown[shown.chars().next().unwrap().len_utf8()..];
            }
            c.text(
                [54., y, 582., 68.],
                shown,
                if self.opponent_search.is_empty() {
                    SECONDARY
                } else {
                    TEXT
                },
                false,
            );
            if active {
                let x = if self.opponent_search.is_empty() {
                    54.
                } else {
                    58. + c.ui.calc_text_size(shown)[0]
                };
                c.rect([x, y + 14., 2., 40.], TEXT);
            }
            let _small = c.ui.push_font(fonts[2]);
            c.text(
                [736., y, 1228., 68.],
                c.t(
                    "Выберите соперника, чтобы сравнить результаты",
                    "Select an opponent to compare results",
                ),
                SECONDARY,
                false,
            );
            if !self.opponent_search.is_empty() {
                c.link([650., y + 2., 62., 64.], ClearRival, "×", false);
            }
            y += 80.;
        } else if duel {
            c.button(
                [36., y, 350., 68.],
                RosterCmd(BackToList),
                c.t("‹ Соперники", "‹ Opponents"),
                false,
            );
            c.text([402., y, 1130., 68.], &data.note, SECONDARY, false);
            c.button(
                [1552., y, 412., 68.],
                Metric(0),
                c.t("Все матчи ›", "All matches ›"),
                false,
            );
            y += 80.;
        } else if local {
            c.text(
                [36., y, 1928., 68.],
                c.t(
                    "Выберите персонажа, чтобы увидеть его вариации",
                    "Select a fighter to see variations",
                ),
                SECONDARY,
                false,
            );
            y += 80.;
        }
        c.rect([36., y, 1928., 68.], TABLE_TITLE);
        let cell = if local && !people { 250. } else { 284. };
        let x = 1964. - if local { 332. } else { 0. } - cell * 4.;
        let popup = self.rival_picker();
        let hint_bottom = 510. + 104. * data.rows.len() as f32;
        let covered = |column: usize, top: f32| {
            popup && top < hint_bottom && x + column as f32 * cell < 36. + suggestion_width(true)
        };
        c.text(
            [62., y, x - 80., 68.],
            if people {
                c.t("Соперник", "Opponent")
            } else if duel {
                c.t("Мой персонаж", "My fighter")
            } else {
                c.t("Персонаж", "Fighter")
            },
            SECONDARY,
            false,
        );
        {
            for (i, title) in [
                c.t("Матчи", "Matches"),
                c.t("Победы", "Wins"),
                c.t("Поражения", "Losses"),
                c.t("% побед", "Win rate"),
            ]
            .iter()
            .enumerate()
            {
                if covered(i, y) {
                    continue;
                }
                let active = i as u8 == q.column;
                let left = x + i as f32 * cell + 6.;
                c.link(
                    [left, y, cell - 12., 68.],
                    RosterCmd(RosterAction::Sort(i as u8)),
                    title,
                    active,
                );
                let mid = left + cell - 25.;
                let dirs: &[f32] = if !active {
                    &[-1., 1.]
                } else if q.ascending {
                    &[-1.]
                } else {
                    &[1.]
                };
                for &sign in dirs {
                    let cy = y + 34. + if active { 0. } else { sign * 6. };
                    for dx in [-6., 6.] {
                        c.list
                            .add_line(
                                [mid + dx, cy - sign * 3.],
                                [mid, cy + sign * 3.],
                                color(if active { GOLD } else { METADATA }),
                            )
                            .thickness(2.)
                            .build();
                    }
                }
            }
        }
        y += 84.;
        if data.total == 0 || local && self.profile.loading {
            let note = if local && self.profile.loading {
                c.t("Считаем результаты…", "Loading results…")
            } else if duel {
                c.t("Персонажи не определены", "No known fighters")
            } else {
                &data.note
            };
            c.text([36., y, 1928., 1080. - y], note, SECONDARY, true);
            return;
        }
        let top = y;
        let stride = ((1164. - y) / q.page_size() as f32).min(120.);
        let h = stride - 2.;
        for (i, r) in data.rows.iter().enumerate() {
            let child = !people && !r.key.is_multiple_of(5);
            let area = [36., y, x - 36., h];
            let expand = Self::roster_target(data, i, ReadRow(i)).unwrap_or(ReadRow(i));
            let selectable = local;
            let highlighted = !local && self.featured_portrait == Some(r.fighter.portrait);
            c.rect(
                [36., y, 1928., h],
                if highlighted || c.focus == Some(expand) {
                    ROW_SELECTED
                } else if (q.offset + i).is_multiple_of(2) {
                    TABLE_DARK
                } else {
                    PANEL
                },
            );
            c.rect([36., y + h, 1928., 2.], TABLE_LINE);
            if highlighted {
                c.rect([36., y, 4., h], STAT_RATE);
            }
            c.hits.push((area, expand));
            if selectable {
                if people {
                    if !popup || y >= hint_bottom {
                        c.opponent_label([62., y, x - 84., h], r);
                    }
                } else if !child {
                    c.text(
                        [36., y, 74., h],
                        if q.expanded == Some(r.key) { "-" } else { "+" },
                        TEXT,
                        true,
                    );
                }
            }
            if !people {
                let left = if child {
                    162.
                } else if local {
                    110.
                } else {
                    62.
                };
                c.profile_portrait(
                    r.fighter.portrait,
                    if child { r.fighter.variation } else { 0 },
                    [left, y + 10., h - 20., h - 20.],
                    0,
                );
                c.text(
                    [left + h, y, x - left - h - 12., h],
                    &r.fighter.name,
                    if child { SECONDARY } else { TEXT },
                    false,
                );
            }
            let s = &r.score;
            for (i, value) in [&s.played, &s.wins, &s.losses, &s.rate].iter().enumerate() {
                if covered(i, y) {
                    continue;
                }
                let ink = match i {
                    1 => STAT_WIN,
                    2 => STAT_LOSS,
                    3 => STAT_RATE,
                    _ => TEXT,
                };
                c.text([x + i as f32 * cell, y, cell, h], value, ink, true);
            }
            if local && !self.unapplied() {
                let top = y + (h - 64.) / 2.;
                c.link([1648., top, 68., 64.], DuelOpen(i), "", false);
                for sign in [-1., 1.] {
                    for (a, b) in [
                        ([-18., -18.], [18., 18.]),
                        ([-18., -18.], [-10., -16.]),
                        ([-18., -18.], [-16., -10.]),
                        ([4., 18.], [18., 4.]),
                    ] {
                        let point =
                            |[x, y]: [f32; 2]| [1682. + sign * x * 0.82, top + 32. + y * 0.82];
                        c.list
                            .add_line(
                                point(a),
                                point(b),
                                color(if self.focus == Some(DuelOpen(i)) {
                                    GOLD
                                } else {
                                    SECONDARY
                                }),
                            )
                            .thickness(2.5)
                            .build();
                    }
                }
                c.link(
                    [1732., top, 216., 64.],
                    Metric(r.key),
                    c.t("Показать матчи", "Show matches"),
                    false,
                );
            }
            y += stride;
        }
        if data.total > data.rows.len() {
            let track = y - top;
            let thumb = (track * data.rows.len() as f32 / data.total as f32).max(28.);
            let offset = (track - thumb) * q.offset as f32 / (data.total - data.rows.len()) as f32;
            c.rect([1958., top, 6., track], STAT_DIVIDER);
            c.rect([1958., top + offset, 6., thumb], METADATA);
        }
        if self.rival_picker() {
            c.hits.retain(|(_, t)| matches!(t, Edit(6) | ClearRival));
            let width = suggestion_width(true);
            let area = [36., 498., width, 12. + 104. * data.rows.len() as f32];
            c.rect(area, PANEL);
            c.frame(area, GOLD);
            for (i, row) in data.rows.iter().enumerate() {
                c.suggestion(
                    [42., 504. + 104. * i as f32, width - 12., 104.],
                    RivalHint(i),
                    &row.suggestion(),
                );
            }
        }
    }
}

impl View {
    pub(super) fn duel_layout(&self, c: &mut Canvas) {
        use Target::*;
        let Some(p) = self.profile.duel.as_deref() else {
            return;
        };
        let fonts = c.ui.fonts().fonts();
        let _body = c.ui.push_font(fonts[1]);
        if let Some(grid) = &p.matrix {
            self.matrix_layout(c, p, grid);
            return;
        }
        let q = &p.query;
        let picking = q.field != 0;
        let busy = self.unapplied() || self.profile.loading;
        let filters = self.profile_filters || !q.picked() || picking;
        self.profile_panels(c, filters, q.picked());
        if filters {
            c.text(
                [FILTER_LEFT, 424., 1360., 60.],
                c.t("Поиск матчапа", "Find a matchup"),
                TEXT,
                false,
            );
            for (i, f) in p.labels.iter().enumerate() {
                let x = FILTER_LEFT + FIELD_STEP * i as f32;
                if q.field as usize == i + 1 {
                    continue;
                }
                let selected = !f.name.is_empty();
                let face = selected && i < 2;
                let target = DuelCmd(i as u8 + 1);
                let area = [x, 512., FIELD_WIDTH, 68.];
                let w = if selected {
                    FIELD_WIDTH - 64.
                } else {
                    FIELD_WIDTH
                };
                c.rect(
                    area,
                    if c.focus == Some(target) {
                        ROW_SELECTED
                    } else {
                        CONTROL
                    },
                );
                c.frame(area, STAT_DIVIDER);
                if !busy {
                    c.hits.push(([x, 512., w, 68.], target));
                }
                if face {
                    c.profile_portrait(f.portrait, f.variation, [x + 10., 521., 50., 50.], 0);
                }
                let left = if face { 74. } else { 18. };
                let label = if selected {
                    &f.name
                } else {
                    Self::filter_hint(c, i)
                };
                let _small = (c.ui.calc_text_size(label)[0] > w - left - 12.)
                    .then(|| c.ui.push_font(fonts[2]));
                if i == 2 && !p.opponent_id.is_empty() {
                    let _small = c.ui.push_font(fonts[2]);
                    c.text([x + left, 512., w - left - 12., 34.], label, TEXT, false);
                    c.text(
                        [x + left, 546., w - left - 12., 34.],
                        &p.opponent_id,
                        STAT_RATE,
                        false,
                    );
                } else {
                    c.text(
                        [x + left, 512., w - left - 12., 68.],
                        label,
                        if selected { TEXT } else { SECONDARY },
                        false,
                    );
                }
                if selected && !busy {
                    c.link(
                        [x + FIELD_WIDTH - 62., 514., 60., 64.],
                        DuelCmd(i as u8 + 4),
                        "×",
                        false,
                    );
                }
            }
            c.filter_reset(
                1964. - INSET,
                512.,
                68.,
                DuelCmd(10),
                !busy && (q.picked() || !q.search.is_empty()),
            );
        }
        if q.nested() {
            c.button(
                [36., 1108., 186., 64.],
                DuelCmd(43),
                c.t("‹ Назад", "‹ Back"),
                false,
            );
        }
        if !q.picked() {
            c.text(
                [36., 680., 1928., 112.],
                c.t(
                    "Сначала выберите бойца, вариацию или соперника",
                    "Choose a character, variation or opponent first",
                ),
                SECONDARY,
                true,
            );
            if picking {
                self.picker_layout(c, p);
            }
            return;
        }
        if busy || !p.enabled && !picking {
            let score_area = [36., 680., 1928., 102.];
            c.rect(score_area, PANEL);
            c.frame(score_area, STAT_DIVIDER);
            let note = if busy {
                c.t("Считаем результаты…", "Loading results…")
            } else {
                &p.note
            };
            c.text(score_area, note, SECONDARY, true);
        } else if !filters {
            c.score_panel(&p.score, 496., 102.);
        }
        let view = [RAIL_LEFT, 1108., RAIL_WIDTH, 64.];
        let caption = c.t("Показать все матчи", "Show all matches");
        if p.enabled && !busy && !picking {
            c.button(view, Metric(240), caption, false);
        } else if !picking {
            c.rect(view, CONTROL);
            c.text(view, caption, DISABLED_TEXT, true);
        }
        if p.enabled && !busy {
            self.sample_layout(c);
        }
        if picking {
            self.picker_layout(c, p);
        }
    }

    fn filter_hint(c: &Canvas, side: usize) -> &'static str {
        match side {
            0 => c.t("Мой персонаж или вариация", "My fighter or variation"),
            1 => c.t(
                "Персонаж или вариация соперника",
                "Opponent’s fighter or variation",
            ),
            _ => c.t("Ник или SteamID соперника", "Opponent’s name or Steam ID"),
        }
    }
    fn picker_bounds(field: u8) -> (f32, f32) {
        let x = FILTER_LEFT + FIELD_STEP * f32::from(field - 1);
        let width = suggestion_width(field == 3);
        (x.min(1964. - INSET - width), width)
    }
    fn picker_layout(&self, c: &mut Canvas, p: &mkx_ipc::profile::DuelPage) {
        use Target::*;
        c.hits.retain(|(_, t)| *t == DuelCmd(10));
        let q = &p.query;
        let i = usize::from(q.field - 1);
        let x = FILTER_LEFT + FIELD_STEP * i as f32;
        let empty = q.search.is_empty();
        let hint = if empty {
            Self::filter_hint(c, i)
        } else {
            &q.search
        };
        let input = [x, 512., FIELD_WIDTH, 68.];
        c.rect(input, CONTROL);
        if c.focus != Some(Edit(7)) {
            c.frame(input, GOLD);
        }
        c.hits.push((input, Edit(7)));
        let text_width = FIELD_WIDTH - 16. - 64. - 12.;
        let mut start = 0;
        if !empty {
            while start < hint.len() && c.ui.calc_text_size(&hint[start..])[0] > text_width - 6. {
                start += hint[start..].chars().next().unwrap().len_utf8();
            }
        }
        {
            let _small = (empty && c.ui.calc_text_size(hint)[0] > text_width)
                .then(|| c.ui.push_font(c.ui.fonts().fonts()[2]));
            c.text(
                [x + 16., 512., text_width, 68.],
                &hint[start..],
                if empty { SECONDARY } else { TEXT },
                false,
            );
        }
        if self.edit == Some(7) {
            let caret = x
                + 16.
                + if empty {
                    0.
                } else {
                    c.ui.calc_text_size(&hint[start..])[0] + 4.
                };
            c.rect([caret, 526., 2., 40.], TEXT);
        }
        c.link(
            [x + FIELD_WIDTH - 62., 514., 60., 64.],
            DuelCmd(11),
            "×",
            false,
        );
        let count = p.choices.len();
        let paged = p.total > mkx_ipc::profile::CHOICE_ROWS;
        let (left, width) = Self::picker_bounds(q.field);
        let list_height = if count == 0 {
            124.
        } else {
            12. + count as f32 * 104.
        };
        let footer = 588. + list_height - 10.;
        let height = list_height + if paged { 72. } else { 0. };
        let area = [left, 588., width, height];
        c.rect(area, PANEL);
        c.frame(area, GOLD);
        if count == 0 {
            let _small = c.ui.push_font(c.ui.fonts().fonts()[2]);
            if let Some((a, b)) = p.note.split_once(". ") {
                c.text(
                    [left + 12., 598., width - 24., 46.],
                    &format!("{a}."),
                    SECONDARY,
                    true,
                );
                c.text([left + 12., 644., width - 24., 48.], b, SECONDARY, true);
            } else {
                c.text(
                    [left + 12., 588., width - 24., height],
                    &p.note,
                    SECONDARY,
                    true,
                );
            }
            return;
        }
        for (n, item) in p.choices.iter().enumerate() {
            let y = 594. + n as f32 * 104.;
            c.suggestion(
                [left + 6., y, width - 12., 104.],
                DuelCmd(20 + n as u8),
                &item.suggestion(),
            );
        }
        if paged {
            c.text(
                [left + 12., footer + 6., width - 24., 62.],
                &format!(
                    "{}–{} / {}     LB / RB",
                    q.offset + 1,
                    q.offset + count,
                    p.total
                ),
                TEXT,
                true,
            );
        }
    }
}

impl View {
    fn matrix_layout(
        &self,
        c: &mut Canvas,
        d: &mkx_ipc::profile::DuelPage,
        p: &mkx_ipc::profile::MatrixPage,
    ) {
        use Target::*;
        let start = usize::from(d.query.matrix_page().unwrap_or_default()) * 7;
        let n = p.columns.len();
        let m = p.rows.len();
        let busy = self.profile.loading || self.unapplied();
        let fonts = c.ui.fonts().fonts();
        let colors = [
            PANEL,
            MATRIX_EMPTY,
            MATRIX_NEUTRAL,
            MATRIX_POOR,
            MATRIX_NEGATIVE,
            MATRIX_EVEN,
            MATRIX_POSITIVE,
            MATRIX_GREAT,
        ];
        let label_x = if d.query.nested() {
            c.link(
                [36., 420., 170., 68.],
                DuelCmd(43),
                c.t("‹ Назад", "‹ Back"),
                false,
            );
            218.
        } else {
            36.
        };
        if n == 0 || busy {
            let note = if self.unapplied() {
                c.t(
                    "Нажмите «Применить», чтобы пересчитать статистику",
                    "Select Apply to update the results",
                )
            } else if busy {
                c.t("Считаем результаты…", "Loading results…")
            } else {
                &d.note
            };
            c.text([36., 498., 1928., 670.], note, SECONDARY, true);
            return;
        }
        let _small = c.ui.push_font(fonts[2]);
        c.text(
            [label_x, 420., 980. - label_x, 68.],
            c.t(
                "% побед · Победы / Поражения · Цвет от 30 матчей с победителем",
                "Win rate · Wins / Losses · Color from 30 decided matches",
            ),
            SECONDARY,
            false,
        );
        for (i, pair) in colors[3..].windows(2).enumerate() {
            let x = 996. + 56. * i as f32;
            let (a, b) = (color(pair[0]), color(pair[1]));
            c.list
                .add_rect_filled_multicolor([x, 447.], [x + 56., 461.], a, b, b, a);
        }
        c.text(
            [1232., 420., 336., 68.],
            "LB / RB   PgUp / PgDn",
            SECONDARY,
            true,
        );
        for (x, cmd, icon, enabled) in [
            (1580., 41, "‹", start > 0),
            (1896., 42, "›", start + n < p.total),
        ] {
            let r = [x, 420., 68., 68.];
            if enabled {
                c.button(r, DuelCmd(cmd), icon, false);
            } else {
                c.rect(r, PANEL);
                c.text(r, icon, DISABLED_TEXT, true);
            }
        }
        c.text(
            [1648., 420., 248., 68.],
            &format!("{}–{} / {}", start + 1, start + n, p.total),
            TEXT,
            true,
        );
        let y = 500.;
        let top = y + 114.;
        let count = MATRIX_ROWS;
        let [first, row, col] = self.matrix_pos;
        let selected = match self.focus {
            Some(MatrixCell(a, b)) => (a, b),
            _ => (row, col),
        };
        let step = (1964. - 400.) / n as f32;
        let width = step - 16.;
        let x = |j: usize| 408. + j as f32 * step;
        c.rect([36., y, 1928., 114.], TABLE_TITLE);
        c.text(
            [52., y, 332., if m > count { 54. } else { 114. }],
            c.t("Я / Соперник", "Me / Opponent"),
            SECONDARY,
            false,
        );
        if m > count {
            c.text(
                [116., y + 54., 204., 60.],
                &format!("{}–{} / {}", first + 1, first + count, m),
                SECONDARY,
                true,
            );
            for (down, left, available) in
                [(false, 52., first > 0), (true, 320., first + count < m)]
            {
                let t = MatrixScroll(down);
                if available {
                    c.link([left, y + 54., 64., 60.], t, "", false);
                }
                let ink = if !available {
                    DISABLED_TEXT
                } else if self.focus == Some(t) {
                    STAT_RATE
                } else {
                    SECONDARY
                };
                let dy = if down { 6. } else { -6. };
                for x in [left + 20., left + 44.] {
                    c.list
                        .add_line([x, y + 84. - dy], [left + 32., y + 84. + dy], color(ink))
                        .thickness(3.)
                        .build();
                }
            }
        }
        for (j, a) in p.columns.iter().enumerate() {
            let name = &a.fighter.name;
            let ink = if j == selected.1 { ACCENT } else { SECONDARY };
            let wrapped = (c.ui.calc_text_size(name)[0] > width)
                .then(|| name.split_once(' '))
                .flatten();
            let size = if wrapped.is_some() { 42. } else { 60. };
            c.profile_portrait(
                a.fighter.portrait,
                0,
                [x(j) + (width - size) / 2., y + 8., size, size],
                0,
            );
            if let Some((a, b)) = wrapped {
                c.text([x(j), y + 50., width, 32.], a, ink, true);
                c.text([x(j), y + 82., width, 32.], b, ink, true);
            } else {
                c.text([x(j), y + 70., width, 42.], name, ink, true);
            }
        }
        let stride = (1168. - top) / count as f32;
        for (i, a) in p.rows.iter().enumerate().skip(first).take(count) {
            let y = top + (i - first) as f32 * stride;
            let t = y + 4.;
            let h = stride - 8.;
            c.rect(
                [36., y, 1928., stride],
                if i.is_multiple_of(2) {
                    TABLE_DARK
                } else {
                    PANEL
                },
            );
            c.rect([36., y + stride - 2., 1928., 2.], TABLE_LINE);
            c.profile_portrait(
                a.fighter.portrait,
                0,
                [52., y + (stride - 64.) / 2., 64., 64.],
                0,
            );
            c.text(
                [132., t, 264., h],
                &a.fighter.name,
                if i == selected.0 { ACCENT } else { TEXT },
                false,
            );
            for j in 0..n {
                let v = p.cells[i * n + j];
                let r = [x(j), t, width, h];
                c.list
                    .add_rect(
                        [r[0], t],
                        [r[0] + width, t + h],
                        color(colors[usize::from(v.tone)]),
                    )
                    .rounding(2. * MATRIX_RADIUS as f32)
                    .filled(true)
                    .build();
                c.hits.push((r, MatrixCell(i, j)));
                if selected == (i, j) {
                    c.list
                        .add_rect(
                            [x(j) + 1., t + 1.],
                            [x(j) + width - 1., t + h - 1.],
                            color(ACCENT),
                        )
                        .rounding(2. * MATRIX_RADIUS as f32)
                        .thickness(2.)
                        .build();
                }
                if v.tone == 0 {
                    c.text(r, "—", MATRIX_QUIET, true);
                    continue;
                }
                let ink = if v.tone == 1 { MATRIX_QUIET } else { TEXT };
                {
                    let _rate = (v.tone >= 2).then(|| c.ui.push_font(fonts[0]));
                    c.text(
                        [x(j), t + h / 2. - 35., width, 35.],
                        &v.rate(c.english),
                        ink,
                        true,
                    );
                }
                c.text([x(j), t + h / 2., width, 35.], &v.record(), ink, true);
            }
        }
    }
}
