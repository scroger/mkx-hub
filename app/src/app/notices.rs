//! Keep actionable notices independent of the last operation and of crash reports.
use super::{MainWindow, NoticeKind};
use crate::ui::NoticeAction;
use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, SharedString};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

pub(super) fn window_focus(window: &slint::Weak<MainWindow>, event: &WindowEvent) {
    if let WindowEvent::Focused(active) = event
        && let Some(ui) = window.upgrade()
    {
        ui.set_window_active(*active);
    }
}

#[derive(PartialEq, Clone)]
struct Notice {
    kind: NoticeKind,
    text: SharedString,
    action: NoticeAction,
    link: SharedString,
}

#[derive(Default)]
struct Queue {
    current: Option<Notice>,
    pending: VecDeque<Notice>,
    id: i32,
}

impl Queue {
    fn push(&mut self, next: Notice) {
        if self.current.as_ref() == Some(&next) {
            self.id = self.id.wrapping_add(1);
            return;
        }
        if self.pending.contains(&next) {
            return;
        }
        if let Some(active) = &self.current {
            if active.kind == NoticeKind::Warning {
                if next.kind == NoticeKind::Warning {
                    let pos = self
                        .pending
                        .iter()
                        .take_while(|n| n.kind == NoticeKind::Warning)
                        .count();
                    self.pending.insert(pos, next);
                } else {
                    self.pending.retain(|n| {
                        n.action == NoticeAction::Release || n.kind == NoticeKind::Warning
                    });
                    self.pending.push_back(next);
                }
                return;
            }
            if active.action == NoticeAction::Release && next.kind != NoticeKind::Warning {
                self.pending.retain(|n| n.kind == NoticeKind::Warning);
                self.pending.push_back(next);
                return;
            }
            if active.action == NoticeAction::Release {
                self.pending.push_back(active.clone());
            }
        }
        self.current = Some(next);
        self.id = self.id.wrapping_add(1);
    }

    fn dismiss(&mut self, id: i32) {
        if id == self.id {
            self.current = self.pending.pop_front();
            self.id = self.id.wrapping_add(1);
        }
    }

    fn remove_matching(&mut self, matches: impl Fn(&Notice) -> bool) -> bool {
        self.pending.retain(|n| !matches(n));
        if self.current.as_ref().is_some_and(matches) {
            self.dismiss(self.id);
            return true;
        }
        false
    }

    fn clear_playback_cancellation(&mut self) -> bool {
        self.remove_matching(|n| n.kind == NoticeKind::PlaybackCancelled)
    }

    fn clear_launch_error(&mut self) -> bool {
        self.remove_matching(|n| n.action == NoticeAction::RetryLaunch)
    }

    fn display(&self, ui: &MainWindow) {
        if let Some(n) = &self.current {
            ui.set_notice_kind(n.kind);
            ui.set_notice_action(n.action);
            ui.set_notice_link(n.link.clone());
            ui.set_toast_text(n.text.clone());
        } else {
            ui.set_toast_text(SharedString::default());
            ui.set_notice_action(NoticeAction::None);
            ui.set_notice_link(SharedString::default());
        }
        ui.set_toast_id(self.id);
    }
}

pub(super) fn install(ui: &MainWindow) {
    let queue = Rc::new(RefCell::new(Queue::default()));
    let weak = ui.as_weak();
    let inbox = queue.clone();
    ui.on_enqueue(move |kind, text, action, link| {
        if let Some(ui) = weak.upgrade() {
            let mut queue = inbox.borrow_mut();
            queue.push(Notice {
                kind,
                text,
                action,
                link,
            });
            queue.display(&ui);
        }
    });
    let weak = ui.as_weak();
    let inbox = queue.clone();
    ui.on_clear_playback_cancellation(move || {
        if let Some(ui) = weak.upgrade() {
            let mut queue = inbox.borrow_mut();
            if queue.clear_playback_cancellation() {
                queue.display(&ui);
            }
        }
    });
    let weak = ui.as_weak();
    let inbox = queue.clone();
    ui.on_clear_launch_error(move || {
        if let Some(ui) = weak.upgrade() {
            let mut queue = inbox.borrow_mut();
            if queue.clear_launch_error() {
                queue.display(&ui);
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_dismiss_notice(move |id| {
        if let Some(ui) = weak.upgrade() {
            let mut queue = queue.borrow_mut();
            queue.dismiss(id);
            queue.display(&ui);
        }
    });
}

#[test]
fn starting_a_replay_forgets_only_the_previous_cancellation() {
    let mut queue = Queue::default();
    let cancelled = Notice {
        kind: NoticeKind::PlaybackCancelled,
        text: "cancelled".into(),
        action: NoticeAction::None,
        link: SharedString::default(),
    };
    queue.push(cancelled.clone());
    queue.clear_playback_cancellation();
    assert!(queue.current.is_none());
    queue.push(Notice {
        kind: NoticeKind::Warning,
        text: "warning".into(),
        ..cancelled.clone()
    });
    let id = queue.id;
    queue.push(cancelled);
    queue.clear_playback_cancellation();
    assert_eq!(queue.current.as_ref().unwrap().text, "warning");
    queue.dismiss(id);
    assert!(queue.current.is_none());
}

#[test]
fn retry_clears_visible_and_queued_launch_errors_only() {
    let mut queue = Queue::default();
    let launch = Notice {
        kind: NoticeKind::Warning,
        text: "launch".into(),
        action: NoticeAction::RetryLaunch,
        link: SharedString::default(),
    };
    queue.push(launch.clone());
    let old = queue.id;
    queue.push(Notice {
        text: "unrelated".into(),
        action: NoticeAction::None,
        ..launch.clone()
    });
    assert!(queue.clear_launch_error());
    queue.dismiss(old);
    assert_eq!(queue.current.as_ref().unwrap().text, "unrelated");
    queue.push(launch);
    assert!(!queue.clear_launch_error());
    assert_eq!(queue.current.as_ref().unwrap().text, "unrelated");
    queue.dismiss(queue.id);
    assert!(queue.current.is_none());
}

#[test]
fn errors_survive_success_duplicates_and_stale_dismissals() {
    let mut queue = Queue::default();
    let warning = |s: &str| Notice {
        kind: NoticeKind::Warning,
        text: s.into(),
        action: NoticeAction::None,
        link: SharedString::default(),
    };
    queue.push(warning("write"));
    let first = queue.id;
    queue.push(Notice {
        kind: NoticeKind::Success,
        text: "installed".into(),
        action: NoticeAction::Release,
        link: SharedString::default(),
    });
    queue.push(warning("read"));
    queue.push(warning("read"));
    assert_eq!(queue.id, first);
    queue.dismiss(first);
    queue.dismiss(first);
    assert_eq!(queue.current.as_ref().unwrap().text, "read");
    queue.dismiss(queue.id);
    assert_eq!(
        queue.current.as_ref().unwrap().action,
        NoticeAction::Release
    );
    queue.dismiss(queue.id);
    assert!(queue.current.is_none());
}

#[test]
fn dismissing_a_foreground_notice_keeps_the_report_open() {
    use slint::platform::{PointerEventButton, WindowEvent as Event};

    let window = super::install_test_window();
    let ui = MainWindow::new().unwrap();
    install(&ui);
    ui.set_animations(false);
    ui.set_section(crate::ui::Section::Settings);
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(900, 520));
    let mut buffer = vec![slint::Rgb8Pixel::default(); 900 * 520];
    let mut draw = || {
        slint::platform::update_timers_and_animations();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut buffer, 900);
        });
    };
    draw();
    ui.set_reviewing(true);
    ui.set_report_pending(true);
    draw();
    ui.invoke_notify(NoticeKind::Warning, "Check the folder".into());
    draw();
    assert!(!ui.get_toast_text().is_empty());

    // At minimum window size the notice crosses the bottom of the report.
    let position = slint::LogicalPosition::new(900. - 36., 520. - 46.);
    let button = PointerEventButton::Left;
    window.dispatch_event(Event::PointerMoved { position });
    window.dispatch_event(Event::PointerPressed { position, button });
    window.dispatch_event(Event::PointerReleased { position, button });
    draw();
    assert!(ui.get_toast_text().is_empty());
    assert!(ui.get_reviewing() && ui.get_report_pending());
    ui.hide().unwrap();
}

#[test]
#[ignore = "isolated UI review without network or file association changes"]
fn notice_window() {
    use std::time::Duration;
    let ui = MainWindow::new().unwrap();
    install(&ui);
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        window_focus(&weak, event);
        EventResult::Propagate
    });
    let en = std::env::var("MKX_TEST_UPDATE_LANGUAGE").unwrap() == "en";
    ui.global::<crate::ui::Locale>().set_english(en);
    ui.set_session_owner(true);
    ui.set_offer_association(true);
    let choices = std::env::var_os("MKX_TEST_NOTICE_CHOICES").is_some();
    if choices {
        ui.set_can_record(true);
        ui.set_offer_plugin(true);
        ui.set_needs_loader(!en);
    }
    ui.set_animations(std::env::var_os("MKX_TEST_REDUCED").is_none());
    let weak = ui.as_weak();
    ui.on_choose_updates(move |_, _| weak.unwrap().set_updates_confirmed(true));
    let weak = ui.as_weak();
    ui.on_toggle_association(move |_| {
        let ui = weak.unwrap();
        ui.set_offer_association(false);
        if choices {
            ui.set_release_version("99.1.0".into());
        }
        ui.invoke_notify(
            NoticeKind::Success,
            if en {
                "Recording saved"
            } else {
                "Запись сохранена"
            }
            .into(),
        );
    });
    let weak = ui.as_weak();
    ui.on_set_animations(move |on| weak.unwrap().set_animations(on));
    slint::Timer::single_shot(Duration::from_secs(30), || {
        let _ = slint::quit_event_loop();
    });
    ui.run().unwrap();
}

#[test]
#[ignore = "isolated feedback UI, Copy link writes the Windows clipboard"]
fn feedback_window() {
    use slint::ComponentHandle;
    let tmp = tempfile::tempdir().unwrap();
    let ui = MainWindow::new().unwrap();
    let en = std::env::var("MKX_TEST_UPDATE_LANGUAGE").unwrap() == "en";
    mkx_locale::set_english(en);
    ui.global::<crate::ui::Locale>().set_english(en);
    ui.set_session_owner(true);
    ui.set_updates_confirmed(true);
    ui.set_live_version("1.2.3".into());
    ui.set_report_version("1.2.3".into());
    install(&ui);
    crate::feedback::install_form(
        &ui,
        tmp.path().to_owned(),
        |file| file.is_file() && std::env::var_os("MKX_TEST_NO_EXPLORER").is_none(),
        |_| false,
    );
    let report = std::env::var_os("MKX_TEST_REPORT").is_some();
    if report {
        mkx_log::RecordingError::GameSave.save(tmp.path()).unwrap();
        let report = mkx_log::latest_report(tmp.path()).unwrap();
        ui.set_report_time(crate::feedback::report_time(&report.text).into());
        ui.set_report_text(report.text.into());
        ui.set_recording_problem("GameSave".into());
        ui.set_reviewing(true);
    }
    use crate::ui::FeedbackAction;
    ui.invoke_feedback(if report {
        FeedbackAction::Report
    } else {
        FeedbackAction::Idea
    });
    slint::Timer::single_shot(std::time::Duration::from_secs(30), || {
        let _ = slint::quit_event_loop();
    });
    ui.run().unwrap();
    if report {
        let files = std::fs::read_dir(mkx_log::directory(tmp.path()).unwrap()).unwrap();
        assert_eq!(
            files
                .filter(|f| f
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|e| e == "zip"))
                .count(),
            1
        );
    }
}

#[test]
fn report_click_does_not_wait_for_explorer_or_close_the_next_report() {
    use crate::ui::FeedbackAction;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    static REVEALS: AtomicUsize = AtomicUsize::new(0);
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    static RELEASE: AtomicBool = AtomicBool::new(false);
    static FINISHED: AtomicBool = AtomicBool::new(false);
    fn wait_for(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(4));
            slint::platform::update_timers_and_animations();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let _window = super::install_test_window();
    let ui = MainWindow::new().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    mkx_log::RecordingError::GameSave.save(tmp.path()).unwrap();
    let report = mkx_log::latest_report(tmp.path()).unwrap();
    ui.set_report_text(report.text.into());
    ui.set_reviewing(true);
    let weak = ui.as_weak();
    ui.on_dismiss_report(move || {
        let ui = weak.unwrap();
        crate::feedback::cancel(&ui);
        ui.set_reviewing(false);
    });
    crate::feedback::install_form(
        &ui,
        tmp.path().to_owned(),
        |file| {
            REVEALS.fetch_add(1, SeqCst);
            let start = Instant::now();
            while !RELEASE.load(SeqCst) && start.elapsed() < Duration::from_secs(6) {
                std::thread::sleep(Duration::from_millis(10));
            }
            FINISHED.store(true, SeqCst);
            file.is_file()
        },
        |_| {
            OPENS.fetch_add(1, SeqCst);
            true
        },
    );
    ui.invoke_feedback(FeedbackAction::Report);
    ui.invoke_feedback(FeedbackAction::Report);
    wait_for(|| REVEALS.load(SeqCst) > 0 && OPENS.load(SeqCst) > 0);
    assert!(!FINISHED.load(SeqCst));
    assert!(ui.get_report_busy() && !ui.get_report_link().is_empty());
    assert_eq!(REVEALS.load(SeqCst), 1);
    assert_eq!(OPENS.load(SeqCst), 1);

    ui.invoke_dismiss_report();
    assert!(!ui.get_reviewing() && !ui.get_report_busy());
    ui.set_reviewing(true);
    ui.set_report_error("other report".into());
    RELEASE.store(true, SeqCst);
    wait_for(|| FINISHED.load(SeqCst));
    let end = Instant::now() + Duration::from_millis(100);
    wait_for(|| Instant::now() >= end);
    assert!(ui.get_reviewing());
    assert_eq!(ui.get_report_error(), "other report");
}
