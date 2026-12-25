//! Motion and messages live on the composition worker. Present only ever sees
//! a complete draw packet. Idle pages have no timer.
use super::*;
use mkx_ipc::overlay::PlaybackEnd;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq)]
enum Message {
    Warning(String),
    InvalidFilter(&'static str),
    Cancelled,
    Failed,
}

struct Toast {
    message: Message,
    last: Instant,
    progress: f32,
    started: Instant,
    exit_from: Option<f32>,
    remaining: Duration,
    hovered: bool,
    area: Option<(Rect, Rect)>,
    layout: Option<(bool, String, f32)>,
}

#[derive(Default)]
pub(super) struct Feedback {
    reduced: bool,
    screen: Option<(u8, u8)>,
    entered: Option<Instant>,
    warning: String,
    date_error: Option<&'static str>,
    waiting: bool,
    toast: Option<Toast>,
    pending: VecDeque<Message>,
    pub(super) next: Option<Instant>,
    light: Light,
}

#[derive(Default)]
struct Light {
    from: f32,
    start: Option<Instant>,
    target: bool,
    level: f32,
}

impl Light {
    fn advance(&mut self, now: Instant, target: bool, reduced: bool) -> f32 {
        if reduced {
            *self = Self::default();
            return 1.;
        }
        if self.target != target {
            self.target = target;
            self.from = self.level;
            self.start = Some(now);
        }
        if let Some(start) = self.start {
            let time = if target { LIGHT_IN } else { LIGHT_OUT };
            let t = now.saturating_duration_since(start).as_secs_f32() / time.as_secs_f32();
            let end = if target { 1. } else { 0. };
            if t >= 1. || self.from == end {
                self.level = end;
                self.start = None;
            } else {
                self.level = self.from + (end - self.from) * easing(t, 0.42);
            }
        }
        self.level
    }
}

impl Feedback {
    pub(super) fn home_light(&mut self, now: Instant, target: Option<bool>) -> f32 {
        let Some(target) = target else {
            self.light = Light::default();
            return 1.;
        };
        let level = self.light.advance(now, target, self.reduced);
        if self.light.start.is_some() {
            self.next = Some(now + FIRST_FRAME);
        }
        level
    }
}

impl Feedback {
    pub(super) fn retry(&mut self) {
        if self.toast.is_none() {
            self.warning.clear();
        }
    }
    pub(super) fn invalid_date(&self) -> bool {
        self.date_error.is_some()
    }
    pub(super) fn remind_date(&mut self, now: Instant) {
        if let Some(text) = self.date_error {
            self.enqueue(Message::InvalidFilter(text), now);
        }
    }

    pub(super) fn validate_date(&mut self, error: Option<&'static str>, now: Instant) {
        if self.date_error == error {
            return;
        }
        self.date_error = error;
        self.pending
            .retain(|m| !matches!(m, Message::InvalidFilter(_)));
        if let Some(t) = &mut self.toast
            && matches!(t.message, Message::InvalidFilter(_))
        {
            // The two fields represent one range. Change its explanation
            // in place, so one Esc dismisses it even after rapid typing.
            if let Some(text) = error {
                t.message = Message::InvalidFilter(text);
                t.layout = None;
                if t.exit_from.take().is_some() {
                    t.started = now;
                }
            } else {
                t.dismiss(now);
            }
        } else if let Some(message) = error {
            self.enqueue(Message::InvalidFilter(message), now);
        }
    }

    pub(super) fn receive(&mut self, page: &Page, now: Instant) {
        self.reduced = page.reduce_motion;
        if page.error != self.warning {
            self.warning.clone_from(&page.error);
            if !page.error.is_empty() {
                self.enqueue(Message::Warning(page.error.clone()), now);
            }
        }
        if page.waiting {
            self.pending.retain(|m| *m != Message::Cancelled);
            if let Some(t) = &mut self.toast
                && t.message == Message::Cancelled
            {
                t.dismiss(now);
            }
        } else if self.waiting {
            match page.playback_end {
                Some(PlaybackEnd::Cancelled) => self.enqueue(Message::Cancelled, now),
                Some(PlaybackEnd::Failed) => self.enqueue(Message::Failed, now),
                None => {}
            }
        }
        self.waiting = page.waiting;
    }

    fn enqueue(&mut self, message: Message, now: Instant) {
        if let Some(t) = &mut self.toast {
            if (t.exit_from.is_none() && t.message == message) || self.pending.contains(&message) {
                return;
            }
            if t.message == Message::Cancelled {
                t.dismiss(now);
            }
            if self.pending.len() < 4 {
                self.pending.push_back(message);
            }
        } else {
            self.toast = Some(Toast::new(message, now));
        }
    }

    pub(super) fn intercept(
        &mut self,
        input: Input,
        pointer: &mut Option<[f32; 2]>,
        now: Instant,
    ) -> bool {
        let Some(t) = &mut self.toast else {
            return false;
        };
        match input {
            Input::Key(Action::Dismiss) => t.dismiss(now),
            Input::Pointer(x, y, click) => {
                let Some((area, close)) = t.area else {
                    return false;
                };
                if !contains(area, x, y) {
                    return false;
                }
                *pointer = Some([x, y]);
                if click && contains(close, x, y) {
                    t.dismiss(now);
                }
            }
            Input::Scroll(_) if t.hovered => {}
            _ => return false,
        }
        true
    }

    pub(super) fn advance(&mut self, screen: (u8, u8), now: Instant) -> f32 {
        if self.reduced {
            self.entered = None;
        } else if self.screen.is_some_and(|s| s != screen) {
            self.entered = Some(now);
        }
        self.screen = Some(screen);
        if self
            .toast
            .as_mut()
            .is_some_and(|t| t.step(now, self.reduced))
        {
            self.toast = self.pending.pop_front().map(|m| {
                let mut next = Toast::new(m, now);
                next.step(now, self.reduced);
                next
            });
        }
        self.next = None;
        if let Some(start) = self.entered {
            let age = now.saturating_duration_since(start);
            if age < PAGE_TIME {
                self.next = Some(now + FIRST_FRAME);
                let x = age.as_secs_f32() / PAGE_TIME.as_secs_f32();
                return PAGE_SHADE * (1. - easing(x, 0.42));
            }
            self.entered = None;
        }
        0.
    }

    pub(super) fn paint(
        &mut self,
        c: &Canvas,
        now: Instant,
        pointer: Option<[f32; 2]>,
        bottom: f32,
    ) {
        if let Some(t) = &mut self.toast {
            t.paint(c, pointer, bottom);
            if t.exit_from.is_some() || t.progress < 1. {
                self.next = Some(now + FIRST_FRAME);
            } else if t.message == Message::Cancelled && !t.hovered {
                let expiry = now + t.remaining;
                self.next = Some(self.next.map_or(expiry, |d| d.min(expiry)));
            }
        }
    }
}

impl Toast {
    fn dismiss(&mut self, now: Instant) {
        if self.exit_from.is_none() {
            self.started = now;
            self.exit_from = Some(self.progress);
        }
    }

    fn new(message: Message, now: Instant) -> Self {
        Self {
            message,
            last: now,
            progress: 0.,
            started: now,
            exit_from: None,
            remaining: NOTICE_TIMEOUT,
            hovered: false,
            area: None,
            layout: None,
        }
    }

    // True when the previous item has fully left the panel.
    fn step(&mut self, now: Instant, reduced: bool) -> bool {
        let dt = now.saturating_duration_since(self.last);
        self.last = now;
        if self.message == Message::Cancelled
            && !self.hovered
            && self.exit_from.is_none()
            && self.progress >= 1.
        {
            self.remaining = self.remaining.saturating_sub(dt);
            if self.remaining.is_zero() {
                self.dismiss(now);
                return reduced;
            }
        }
        let t = if reduced {
            1.
        } else {
            now.saturating_duration_since(self.started).as_secs_f32() / HIGHLIGHT_TIME.as_secs_f32()
        };
        let fraction = easing(t, 0.);
        self.progress = self
            .exit_from
            .map_or(fraction, |height| height * (1. - fraction));
        self.exit_from.is_some() && self.progress <= 0.
    }

    fn paint(&mut self, c: &Canvas, pointer: Option<[f32; 2]>, bottom: f32) {
        let text = match &self.message {
            Message::Warning(s) => s.as_str(),
            Message::InvalidFilter(s) => s,
            Message::Cancelled => c.t(
                "Запуск повтора отменён. Игра остаётся открытой.",
                "Replay launch cancelled. The game stays open.",
            ),
            Message::Failed => c.t(
                "Не удалось запустить повтор. Подробности в лаунчере.",
                "Could not start the replay. See the launcher for details.",
            ),
        };
        let info = self.message == Message::Cancelled;
        let edge = if info { PANEL_OUTLINE } else { GOLD };
        let _small = c.ui.push_font(c.ui.fonts().fonts()[2]);
        let gap = 2. * OUTER_GAP as f32;
        let inset = 2. * TIGHT_GAP as f32;
        let side = 2. * CONTROL_HEIGHT as f32;
        let w = 2. * NOTICE_WIDTH as f32;
        let content = w - 2. * (inset + side);
        let x = WIDTH as f32 - gap - w;
        // All draw packets use the same font atlas and logical width. Reuse
        // text metrics across the transition, hover and queue updates.
        if self
            .layout
            .as_ref()
            .is_some_and(|(english, ..)| *english != c.english)
        {
            self.layout = None;
        }
        let (_, wrapped, htext) = self.layout.get_or_insert_with(|| {
            let wrapped = wrap(text, content, |s| c.ui.calc_text_size(s)[0]);
            let height = c.ui.calc_text_size(&wrapped)[1];
            (c.english, wrapped, height)
        });
        let htext = *htext;
        let h = (htext + 2. * inset).max(side) + 2. * inset;
        // The entire toast moves, always at full opacity. Keep Cancel uncovered.
        let y = bottom - (h + gap) * self.progress;
        let area = [x, y, w, h.min(bottom - y)];
        let close = [x + w - inset - side, y + (h - side) / 2., side, side];
        self.area = Some((area, close));
        self.hovered = pointer.is_some_and(|[px, py]| contains(area, px, py));
        if y >= bottom {
            return;
        }
        c.list.with_clip_rect([x, y], [x + w, bottom], || {
            c.rect([x, y, w, h], PANEL);
            c.frame([x + 1., y + 1., w - 2., h - 2.], edge);
            let cy = y + h / 2.;
            let cx = x + inset + side / 2.;
            let r = ICON_SIZE as f32;
            let line = |a, b, ink| {
                c.list.add_line(a, b, color(ink)).thickness(3.).build();
            };
            if info {
                c.list
                    .add_circle([cx, cy], r * 0.83, color(ACCENT))
                    .thickness(2.5)
                    .build();
                line([cx, cy - 6.], [cx, cy - 4.], ACCENT);
                line([cx, cy - 1.], [cx, cy + 6.], ACCENT);
            } else {
                let top = [cx, cy - r];
                let left = [cx - r, cy + r * 0.85];
                let right = [cx + r, cy + r * 0.85];
                line(left, top, GOLD);
                line(top, right, GOLD);
                line(left, right, GOLD);
                line([cx, cy - r * 0.3], [cx, cy + 2.], GOLD);
                line([cx, cy + 5.], [cx, cy + 8.], GOLD);
            }
            let ink = if pointer.is_some_and(|[px, py]| contains(close, px, py)) {
                TEXT
            } else {
                SECONDARY
            };
            let dx = close[0] + side / 2.;
            for sign in [-1., 1.] {
                let offset = sign * r * 0.68;
                line(
                    [dx - r * 0.68, cy - offset],
                    [dx + r * 0.68, cy + offset],
                    ink,
                );
            }
            c.list.add_text(
                [cx + side / 2., (cy - htext / 2.).round()],
                color(TEXT),
                wrapped.as_str(),
            );
        });
    }
}

// Match Slint ease-out (x1=0) and ease-in-out (x1=.42). Invert the
// horizontal cubic before evaluating y. Runs only while something moves.
fn easing(x: f32, x1: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..12 {
        let t = (lo + hi) * 0.5;
        let u = 1. - t;
        if t * (3. * u * (u * x1 + 0.58 * t) + t * t) < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    let t = (lo + hi) * 0.5;
    t * t * (3. - 2. * t)
}

// Input is limited to 512 bytes by Page::matches. Keep long, unbroken
// fragments inside the notification, even in translated messages.
fn wrap(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for word in text.split_whitespace() {
        if start < out.len() {
            if measure(&out[start..]) + measure(" ") + measure(word) > width {
                out.push('\n');
                start = out.len();
            } else {
                out.push(' ');
            }
        }
        if measure(word) <= width {
            out.push_str(word);
            continue;
        }
        for ch in word.chars() {
            let i = out.len();
            out.push(ch);
            if i > start && measure(&out[start..]) > width {
                out.insert(i, '\n');
                start = i + 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::super::wakeup;
    use super::*;
    use mkx_ipc::overlay::Row;

    fn error() -> Page {
        Page {
            error: "Не удалось восстановить запись. Проверьте файл в папке deleted и права на папку записей.".into(),
            ..Default::default()
        }
    }

    #[test]
    fn home_light_uses_the_block_and_current_input_source() {
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 4;
        v.focus = Some(Target::Tab(4));
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        v.draw(&mut composer, &[]).unwrap();
        assert!(!v.highlight_home());
        v.input(Input::Key(Action::Down));
        assert_eq!(v.focus, Some(Target::Resume));
        assert!(v.highlight_home());
        v.input(Input::Pointer(200., 40., false));
        assert!(!v.highlight_home());
        v.input(Input::Pointer(200., 850., false));
        assert!(v.highlight_home());
        v.profile.position = 1;
        v.profile.recent.push(Default::default());
        assert!(!v.highlight_home());
        v.input(Input::Pointer(200., 350., false));
        assert!(v.highlight_home());
        v.account_menu = true;
        assert!(!v.highlight_home());
        v.account_menu = false;
        v.pointer = None;
        for target in [Target::FullProfile, Target::Recent(0), Target::Featured(0)] {
            v.focus = Some(target);
            assert!(v.highlight_home());
        }
        v.focus = Some(Target::LatestRow(0));
        assert!(!v.highlight_home());
    }

    #[test]
    fn home_light_reverses_without_a_jump_and_stops_scheduling_frames() {
        let mut f = Feedback::default();
        let start = Instant::now();
        let mut at = |delta: Duration, active: Option<bool>, reduced: bool| {
            let now = start + delta;
            f.reduced = reduced;
            f.advance((4, 0), now);
            (f.home_light(now, active), f.next.is_some())
        };
        assert_eq!(at(Duration::ZERO, Some(false), false), (0., false));
        assert_eq!(at(Duration::ZERO, Some(true), false), (0., true));
        let mid = LIGHT_IN / 2;
        let (level, awake) = at(mid, Some(true), false);
        assert!(awake && (level - 0.5).abs() < 0.01);
        assert_eq!(at(mid, Some(false), false), (level, true));
        assert_eq!(at(mid + LIGHT_OUT, Some(false), false), (0., false));
        assert_eq!(at(mid + LIGHT_OUT, None, false), (1., false));
        assert_eq!(at(mid + LIGHT_OUT, Some(false), true), (1., false));
        let next = LIGHT_IN + LIGHT_OUT;
        assert_eq!(at(next, Some(true), false), (0., true));
        assert_eq!(at(next + LIGHT_IN, Some(true), false), (1., false));
    }

    #[test]
    fn only_a_visible_transition_wakes_the_worker_and_never_issues_a_query() {
        let start = Instant::now();
        let mut v = View::default();
        v.open(Scene::Menu);
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        v.draw_at(&mut c, &[], start).unwrap();
        assert!(wakeup(&v, start).is_none());
        v.tab = 3;
        v.draw_at(&mut c, &[], start).unwrap();
        assert!(matches!(wakeup(&v,start),Some((t,Input::Redraw)) if t==start+FIRST_FRAME));
        v.draw_at(&mut c, &[], start + PAGE_TIME).unwrap();
        assert!(wakeup(&v, start).is_none());
        v.select_section(4);
        v.draw_at(&mut c, &[], start + PAGE_TIME).unwrap();
        assert!(v.next_frame().is_some());
        // Refresh of the queued replay has its own deadline.
        v.page.waiting = true;
        assert!(matches!(
            wakeup(&v, start - Duration::from_millis(200)),
            Some((_, Input::Refresh))
        ));
        let quiet = Page {
            reduce_motion: true,
            ..Default::default()
        };
        v.update_at(quiet, start + PAGE_TIME);
        v.select_section(2);
        v.draw_at(&mut c, &[], start + PAGE_TIME).unwrap();
        assert!(wakeup(&v, start).is_none());
    }

    #[test]
    fn warning_does_not_change_focus_or_activate_a_covered_row_or_a_popup() {
        let mut v = View::default();
        v.open(Scene::Menu);
        let now = Instant::now();
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        v.update_at(error(), now);
        v.focus = Some(Target::Tab(0));
        v.draw_at(&mut c, &[], now).unwrap();
        let mid = now + HIGHLIGHT_TIME / 2;
        v.draw_at(&mut c, &[], mid).unwrap();
        let y = v.feedback.toast.as_ref().unwrap().area.unwrap().0[1];
        let later = now + Duration::from_secs(60);
        v.draw_at(&mut c, &[], later).unwrap();
        assert!(v.next_frame().is_none());
        let (r, x) = v.feedback.toast.as_ref().unwrap().area.unwrap();
        assert!(r[1] < y && y < HEIGHT as f32);
        v.hits.push((r, Target::Watch(0)));
        assert!(matches!(
            v.input(Input::Pointer(r[0] + 40., r[1] + 24., true)),
            Effect::Draw
        ));
        assert_eq!(v.focus, Some(Target::Tab(0)));
        assert!(v.feedback.toast.as_ref().unwrap().exit_from.is_none());
        assert!(v.feedback.intercept(
            Input::Pointer(x[0] + 10., x[1] + 10., true),
            &mut v.pointer,
            later
        ));
        v.draw_at(&mut c, &[], later + HIGHLIGHT_TIME / 2).unwrap();
        assert!(v.feedback.toast.as_ref().unwrap().area.unwrap().0[1] > r[1]);
        v.draw_at(&mut c, &[], later + HIGHLIGHT_TIME).unwrap();
        assert!(v.feedback.toast.is_none());
        v.update_at(error(), later + HIGHLIGHT_TIME);
        assert!(v.feedback.toast.is_none());
        v.open(Scene::Menu);
        v.update_at(
            Page {
                reduce_motion: true,
                ..error()
            },
            now,
        );
        v.input(Input::Help);
        v.draw_at(&mut c, &[], now).unwrap();
        assert!(v.feedback.toast.is_some() && v.next_frame().is_none());
        assert!(matches!(v.input(Input::Key(Action::Dismiss)), Effect::Draw));
        v.draw_at(&mut c, &[], now).unwrap();
        assert!(v.feedback.toast.is_none() && v.help);
        v.input(Input::Key(Action::Dismiss));
        assert!(!v.help);
        v.open_help(true);
        assert!(matches!(
            v.input(Input::Key(Action::Dismiss)),
            Effect::Control(EXIT)
        ));
    }

    #[test]
    fn cancellation_only_on_confirmation_pauses_under_pointer_and_never_hides_cancel() {
        let mut v = View::default();
        v.open(Scene::Replay);
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let start = Instant::now();
        let result = Page {
            playback_end: Some(PlaybackEnd::Cancelled),
            reduce_motion: true,
            ..Default::default()
        };
        v.update_at(result.clone(), start);
        assert!(v.feedback.toast.is_none());
        v.update_at(
            Page {
                waiting: true,
                ..Default::default()
            },
            start,
        );
        v.update_at(Page::default(), start);
        assert!(v.feedback.toast.is_none());
        let waiting = Page {
            waiting: true,
            reduce_motion: true,
            rows: vec![Row {
                id: 1,
                ..Default::default()
            }],
            total: 1,
            ..error()
        };
        v.update_at(waiting.clone(), start);
        v.card = Some(1);
        v.focus = Some(Target::Cancel);
        v.draw_at(&mut c, &[], start).unwrap();
        let area = v.feedback.toast.as_ref().unwrap().area.unwrap().0;
        let cancel = v.hits.iter().find(|h| h.1 == Target::Cancel).unwrap().0;
        assert!(area[1] + area[3] < cancel[1]);
        v.input(Input::Key(Action::Dismiss));
        v.draw_at(&mut c, &[], start).unwrap();
        assert_eq!(v.focus, Some(Target::Cancel));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Cancel { profile: false })
        ));
        v.update_at(waiting.clone(), start);
        assert!(v.feedback.toast.is_none());
        v.update_at(
            Page {
                rows: waiting.rows,
                total: 1,
                ..result.clone()
            },
            start,
        );
        assert_eq!(v.focus, Some(Target::Back));
        v.draw_at(&mut c, &[], start).unwrap();
        let r = v.feedback.toast.as_ref().unwrap().area.unwrap().0;
        assert!(matches!(
            v.feedback.toast.as_ref().unwrap().message,
            Message::Cancelled
        ));
        assert_eq!(v.next_frame(), Some(start + NOTICE_TIMEOUT));
        v.input(Input::Pointer(r[0] + 20., r[1] + 20., false));
        v.draw_at(&mut c, &[], start).unwrap();
        assert!(v.next_frame().is_none());
        let end = start + 2 * NOTICE_TIMEOUT;
        v.input(Input::Pointer(0., 0., false));
        v.draw_at(&mut c, &[], end).unwrap();
        assert_eq!(v.next_frame(), Some(end + NOTICE_TIMEOUT));
        v.draw_at(&mut c, &[], end + NOTICE_TIMEOUT).unwrap();
        assert!(v.feedback.toast.is_none());
        v.update_at(result, end + NOTICE_TIMEOUT);
        assert!(v.feedback.toast.is_none());
    }

    #[test]
    fn cancellation_keeps_all_profile_projections_and_focus_valid() {
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        for section in 0..=8 {
            let mut v = View::default();
            v.open(Scene::Menu);
            v.tab = if section == 8 { 4 } else { 3 };
            if v.tab == 3 {
                v.select_section(section);
            }
            v.profile.position = 1;
            v.profile.count = 1;
            v.page.waiting = true;
            v.focus = Some(Target::Cancel);
            v.draw(&mut c, &[]).unwrap();
            let Effect::Request(action) = v.input(Input::Key(Action::Accept)) else {
                panic!("missing Cancel on {section}")
            };
            assert_eq!(action, Command::Cancel { profile: true });
            let req = Request {
                session: 1,
                serial: 2,
                query: v.request_query(),
                action,
            };
            assert!(
                req.valid() && req.expects_profile(),
                "{section} {:?}",
                req.query
            );
            let page = Page {
                session: 1,
                serial: 2,
                profile: Some(Box::default()),
                playback_end: Some(PlaybackEnd::Cancelled),
                ..Default::default()
            };
            assert!(page.matches(&req));
            v.update(page);
            v.draw(&mut c, &[]).unwrap();
            assert_eq!(v.focus, Some(Target::Tab(v.tab)));
            assert!(!v.hits.iter().any(|h| h.1 == Target::Cancel));
            assert!(!matches!(
                v.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Watch(_))
            ));
        }
    }

    #[test]
    fn cancelling_from_home_card_does_not_requeue_on_second_accept() {
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 0;
        v.recent_card = Some((23, Target::Recent(0), Box::default()));
        let mut page = Page {
            session: 1,
            serial: 4,
            waiting: true,
            total: 1,
            rows: vec![Row {
                id: 4,
                ..Default::default()
            }],
            ..Default::default()
        };
        v.update(page.clone());
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        v.draw(&mut c, &[]).unwrap();
        assert_eq!(v.focus, Some(Target::Cancel));
        let Effect::Request(action) = v.input(Input::Key(Action::Accept)) else {
            panic!("cancel action")
        };
        let req = Request {
            session: 1,
            serial: 4,
            query: v.request_query(),
            action,
        };
        assert_eq!(req.action, Command::Cancel { profile: false });
        assert_eq!(req.query.recent, Some(23));
        page.waiting = false;
        page.playback_end = Some(PlaybackEnd::Cancelled);
        assert!(req.valid() && !req.expects_profile() && page.matches(&req));
        v.update(page);
        v.draw(&mut c, &[]).unwrap();
        assert_eq!(v.focus, Some(Target::Back));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { step: 0, .. })
        ));
        assert!(v.home() && v.card.is_none());
    }

    #[test]
    fn clearing_a_date_retracts_only_its_warning_and_a_new_error_survives() {
        let mut f = Feedback::default();
        let now = Instant::now();
        let bad = Page {
            reduce_motion: true,
            waiting: true,
            ..error()
        };
        f.receive(
            &Page {
                waiting: true,
                reduce_motion: true,
                ..Default::default()
            },
            now,
        );
        f.validate_date(Some("Invalid date"), now);
        f.advance((0, 0), now);
        assert!(matches!(
            f.toast.as_ref().unwrap().message,
            Message::InvalidFilter(_)
        ));
        f.validate_date(None, now);
        f.receive(
            &Page {
                reduce_motion: true,
                playback_end: Some(PlaybackEnd::Failed),
                ..Default::default()
            },
            now,
        );
        f.advance((0, 0), now);
        assert!(matches!(f.toast.as_ref().unwrap().message, Message::Failed));
        f.receive(&bad, now);
        f.receive(&bad, now);
        assert_eq!(f.pending.len(), 1);
        f.intercept(Input::Key(Action::Dismiss), &mut None, now);
        f.advance((0, 0), now);
        assert!(matches!(
            f.toast.as_ref().unwrap().message,
            Message::Warning(_)
        ));
        assert!(f.pending.is_empty());
    }

    #[test]
    fn partial_dates_preserve_rows_selection_summary_and_the_last_valid_query() {
        for english in [false, true] {
            let mut v = View::default();
            v.open(Scene::Menu);
            v.query.from = "12.01.2026".to_owned();
            v.query.until = "20.01.2026".to_owned();
            v.query.recorded = true;
            v.query.segment = Some((21, 1));
            v.update(Page {
                total: 12,
                rows: (1..=12)
                    .map(|id| Row {
                        id,
                        ..Default::default()
                    })
                    .collect(),
                summary: Some(Default::default()),
                english,
                reduce_motion: true,
                ..Default::default()
            });
            v.first = 2;
            v.selected = Some(5);
            v.edit = Some(2);
            v.focus = Some(Target::Edit(2));
            let original = v.request_query();
            let page = v.page.clone();
            assert!(matches!(v.input(Input::Char('\u{8}')), Effect::Draw));
            assert_eq!(v.request_query(), original);
            assert_eq!(v.refresh_query(), original);
            assert_eq!(v.date_draft.as_ref().unwrap()[0], "12.01.202");
            let _imgui = lock_imgui();
            let mut c = Composer::new().unwrap();
            v.draw(&mut c, &[]).unwrap();
            let Message::InvalidFilter(msg) = v.feedback.toast.as_ref().unwrap().message else {
                panic!()
            };
            assert_eq!(msg.starts_with("Enter"), english);
            assert!(
                !v.hits
                    .iter()
                    .any(|entry| entry.1 == Target::HistoryPanel(true))
            );
            let clear = v.hits.iter().find(|h| h.1 == Target::Clear).unwrap().0;
            for (x, y, click) in [(clear[0] + 3., clear[1] + 3., false), (1850., 156., true)] {
                v.input(Input::Pointer(x, y, click));
                assert_eq!(v.focus, Some(Target::Edit(2)));
                assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::Draw));
                assert_eq!(v.edit, Some(2));
                assert_eq!(v.request_query(), original);
            }
            v.focus = Some(Target::Clear);
            assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::Draw));
            assert_eq!(v.focus, Some(Target::Edit(2)));
            assert_eq!(v.request_query(), original);
            v.input(Input::Help);
            v.input(Input::Key(Action::Dismiss));
            v.draw(&mut c, &[]).unwrap();
            assert!(v.feedback.toast.is_none() && v.help);
            v.input(Input::Key(Action::Dismiss));
            assert!(matches!(v.input(Input::Char('7')), Effect::Draw));
            v.draw(&mut c, &[]).unwrap();
            let Message::InvalidFilter(msg) = v.feedback.toast.as_ref().unwrap().message else {
                panic!()
            };
            assert_eq!(msg.starts_with("Start"), english);
            assert_eq!((v.first, v.selected), (2, Some(5)));
            assert_eq!(v.page, page);
            assert_eq!(v.refresh_query(), original);
            v.input(Input::Char('\u{8}'));
            assert!(matches!(v.input(Input::Char('6')), Effect::Draw));
            v.draw(&mut c, &[]).unwrap();
            assert!(v.date_draft.is_none() && v.feedback.toast.is_none());
            assert!(
                v.hits
                    .iter()
                    .any(|entry| entry.1 == Target::HistoryPanel(true))
            );
            assert_eq!((v.first, v.selected), (2, Some(5)));
            v.input(Input::Char('\u{8}'));
            assert!(matches!(
                v.input(Input::Char('5')),
                Effect::Request(Command::Browse)
            ));
            assert_eq!(v.query.from, "12.01.2025");
            assert_eq!(v.query.until, original.until);
            assert_eq!(v.query.segment, original.segment);
            assert_eq!(v.first, 0);
        }
    }

    #[test]
    fn unfinished_end_date_stays_local_until_valid_and_reverts_on_escape() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.edit = Some(3);
        v.focus = Some(Target::Edit(3));
        for digit in "29.02.2025".chars() {
            assert!(matches!(v.input(Input::Char(digit)), Effect::Draw));
        }
        assert!(v.refresh_query().until.is_empty());
        assert!(v.feedback.pending.is_empty());
        assert!(
            matches!(v.feedback.toast.as_ref().map(|t|&t.message),Some(Message::InvalidFilter(text)) if text.starts_with("Такой даты нет"))
        );
        v.input(Input::Key(Action::Dismiss));
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        v.draw(&mut c, &[]).unwrap();
        v.input(Input::Key(Action::Dismiss));
        assert!(v.edit.is_none() && v.date_draft.is_none());
        assert_eq!(v.focus, Some(Target::Edit(3)));
        v.edit = Some(3);
        for digit in "29.02.202".chars() {
            assert!(matches!(v.input(Input::Char(digit)), Effect::Draw));
        }
        assert!(matches!(
            v.input(Input::Char('4')),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.request_query().until, "29.02.2024");
    }

    #[test]
    fn wraps_at_spaces_and_inside_an_overlong_unicode_word() {
        let text = wrap("a\nбвгд  hello   world", 3., |s| {
            s.chars().count() as f32
        });
        assert_eq!(text, "a\nбвг\nд\nhel\nlo\nwor\nld");
    }
}
