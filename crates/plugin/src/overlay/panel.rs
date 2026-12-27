//! Input and rendering never wait for the launcher. Each opening gets its
//! own generation so late replies cannot reopen the panel or change playback.
use super::{Action, Scene, archive};
use mkx_game::hud::{
    Frame,
    panel::{Composer, Panel, Picture},
};
use mkx_ipc::overlay::{Action as Command, Page, Query, Request};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{
    Arc, Mutex, OnceLock,
    mpsc::{RecvTimeoutError, SyncSender, sync_channel},
};
use std::time::{Duration, Instant};

mod view;
use view::View;

#[derive(Clone, Copy, Debug)]
pub(super) enum Input {
    Open(Scene, bool),
    Transition(Scene),
    Help,
    Key(Action),
    Char(char),
    Pointer(f32, f32, bool),
    Scroll(bool),
    Playback(u8, bool),
    Refresh,
    Redraw,
    Close,
}

static WORKER: OnceLock<SyncSender<(u64, Input)>> = OnceLock::new();
static EPOCH: AtomicU64 = AtomicU64::new(0);
static OPEN_EPOCH: AtomicU64 = AtomicU64::new(0);
static FRAME: Mutex<Option<(u64, Arc<Panel>)>> = Mutex::new(None);
static SIZE: Mutex<Option<(u64, Frame)>> = Mutex::new(None);
static PRESENTED: AtomicU64 = AtomicU64::new(0);
static EXIT_INTENT: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub(super) fn take_exit(serial: u64) -> bool {
    EXIT_INTENT
        .try_lock()
        .is_ok_and(|mut slot| slot.take() == Some((EPOCH.load(Ordering::Acquire), serial)))
}

static COMMAND: AtomicU64 = AtomicU64::new(0);
pub(crate) const EXIT: u8 = 255;
pub(crate) const PAUSE: u8 = 6;
pub(crate) const STEP: u8 = 7;

pub(super) fn post(input: Input) -> bool {
    post_for(EPOCH.load(Ordering::Acquire), input)
}

fn post_for(epoch: u64, input: Input) -> bool {
    if matches!(
        input,
        Input::Key(_) | Input::Pointer(..) | Input::Scroll(_) | Input::Char(_)
    ) && PRESENTED.load(Ordering::Acquire) != epoch
    {
        return false;
    }
    WORKER
        .get()
        .is_some_and(|tx| tx.try_send((epoch, input)).is_ok())
}
/// Runs on the pipe thread. Never wake a closed panel or invalidate a later opening.
pub(crate) fn changed() {
    let epoch = OPEN_EPOCH.load(Ordering::Acquire);
    if epoch != 0 && epoch == EPOCH.load(Ordering::Acquire) {
        post_for(epoch, Input::Refresh);
    }
}
pub(super) fn open(scene: Scene, help: bool) -> bool {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    post(Input::Open(scene, help))
}
pub(super) fn transition(scene: Scene) -> bool {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    post(Input::Transition(scene))
}

fn allowed(passive: bool, action: &Command) -> bool {
    // Whitelist only local reads and temporary filters. Never let a stale hit
    // change the viewed account, settings, queue or recordings.
    !passive
        || matches!(
            action,
            Command::Browse | Command::Profile { step: 0, .. } | Command::Period { .. }
        )
}

pub(crate) fn close() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    OPEN_EPOCH.store(0, Ordering::Release);
    post(Input::Close);
}
pub(crate) fn packet() -> Option<(u64, Arc<Panel>)> {
    let guard = FRAME.try_lock().ok()?;
    let (generation, packet) = guard.as_ref()?;
    (*generation == EPOCH.load(Ordering::Acquire)).then(|| (*generation, packet.clone()))
}
pub(crate) fn painted(epoch: u64, frame: Frame) -> bool {
    // A previous Present can finish after the next opening. Never arm input
    // for that opening until its own geometry is available.
    if epoch != EPOCH.load(Ordering::Acquire) {
        return false;
    }
    let Ok(mut size) = SIZE.try_lock() else {
        return false;
    };
    if *size != Some((epoch, frame)) {
        *size = Some((epoch, frame));
        PRESENTED.store(epoch, Ordering::Release);
    }
    true
}
pub(crate) fn pointer(x: f32, y: f32, pressed: bool) {
    let Some((epoch, frame)) = SIZE.try_lock().ok().and_then(|v| *v) else {
        return;
    };
    let [px, py] = frame.panel_position([x, y], [view::WIDTH, view::HEIGHT]);
    post_for(epoch, Input::Pointer(px, py, pressed));
}
fn command(epoch: u64, code: u8) {
    COMMAND.store((epoch << 8) | code as u64, Ordering::Release);
}
pub(super) fn exiting() -> bool {
    COMMAND.load(Ordering::Acquire) == (EPOCH.load(Ordering::Acquire) << 8) | u64::from(EXIT)
}
pub(crate) fn playback(speed: u8, paused: bool) {
    thread_local! {static PREVIOUS:std::cell::Cell<(u64,u8,bool)>=const {std::cell::Cell::new((0,0,false))};}
    let state = (EPOCH.load(Ordering::Acquire), speed, paused);
    if PREVIOUS.get() != state && post(Input::Playback(speed, paused)) {
        PREVIOUS.set(state);
    }
}
pub(crate) fn take() -> u8 {
    let Ok(value) = COMMAND.try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
        (v as u8 != EXIT || v >> 8 != EPOCH.load(Ordering::Acquire)).then_some(0)
    }) else {
        return 0;
    };
    if value >> 8 == EPOCH.load(Ordering::Acquire) {
        value as u8
    } else {
        0
    }
}
fn art() -> Vec<Option<Arc<Picture>>> {
    let Ok(exe) = std::env::current_exe() else {
        return vec![];
    };
    let Some(root) = exe.ancestors().nth(3) else {
        return vec![];
    };
    mkx_archive::art::load(&root.join("Asset"))
        .into_iter()
        .map(|slot| {
            slot.map(|(width, rgba)| {
                Arc::new(Picture {
                    width,
                    height: width,
                    rgba,
                })
            })
        })
        .collect()
}

fn append_brand(pictures: &mut Vec<Option<Arc<Picture>>>, brand: Option<mkx_archive::art::Brand>) {
    use mkx_archive::art::Brand;
    if let Some(b) = brand {
        for ((width, height), rgba) in [(Brand::DRAGON, b.dragon), (Brand::TITLE, b.title)] {
            pictures.push(Some(Arc::new(Picture {
                width,
                height,
                rgba,
            })));
        }
    } else {
        pictures.extend([None, None]);
    }
}

/// Timed transitions never poll the launcher. An idle, static panel blocks
/// on input, and queue checks retain their own deadline during transitions.
fn wakeup(view: &View, checked: Instant) -> Option<(Instant, Input)> {
    let next = view.next_frame();
    if view.page.waiting || view.profile_loading() {
        let poll = checked + Duration::from_millis(450);
        if next.is_none_or(|frame| poll <= frame) {
            return Some((poll, Input::Refresh));
        }
    }
    next.map(|frame| (frame, Input::Redraw))
}

pub(crate) fn start() {
    let (tx, rx) = sync_channel(128);
    if WORKER.set(tx).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let Some(mut composer) = Composer::new() else {
            return;
        };
        let mut view = View::default();
        let mut serial = 0;
        let mut current = 0;
        let mut session = 0;
        let mut pictures = Vec::new();
        let mut backdrop_key = None;
        let mut menu_strip = None;
        let mut opened = false;
        let mut checked = Instant::now();
        let mut lab = crate::lab::Reader::default();
        'worker: loop {
            if crate::lab::journal_enabled() {
                lab.poll(&mut composer);
            }
            let next = if opened && current == EPOCH.load(Ordering::Acquire) {
                wakeup(&view, checked)
            } else {
                None
            };
            let item = if let Some((deadline, event)) = next {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(pair) => pair,
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => (current, event),
                }
            } else if crate::lab::journal_enabled() {
                let wait = if crate::lab::watching() { 30 } else { 200 };
                match rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(pair) => pair,
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => continue,
                }
            } else {
                let Ok(pair) = rx.recv() else {
                    break;
                };
                pair
            };
            let (generation, input) = item;
            if generation != EPOCH.load(Ordering::Acquire) {
                continue;
            }
            if matches!(input, Input::Close) {
                opened = false;
                if let Ok(mut packet) = FRAME.lock() {
                    *packet = None;
                }
                continue;
            }
            let mut action = None;
            if let Input::Open(scene, help) = input {
                current = generation;
                opened = true;
                OPEN_EPOCH.store(current, Ordering::Release);
                if session != crate::ipc::listener() {
                    session = crate::ipc::listener();
                    view = View::default();
                }
                view.open(scene);
                view.open_help(help);
                action = Some(view.refresh_action());
            } else if let Input::Transition(scene) = input {
                current = generation;
                opened = true;
                OPEN_EPOCH.store(current, Ordering::Release);
                if session != crate::ipc::listener() || session == 0 {
                    command(generation, EXIT);
                    continue;
                }
                view.transition(scene);
                action = Some(view.refresh_action());
            } else if !opened || current != generation {
                continue;
            } else if matches!(input, Input::Refresh) {
                action = Some(view.refresh_action());
            } else if let Input::Playback(speed, paused) = input {
                view.speed = speed;
                view.paused = paused;
                if view.page.waiting {
                    action = Some(view.refresh_action());
                }
            } else if !matches!(input, Input::Redraw) {
                match view.input(input) {
                    view::Effect::None => continue,
                    view::Effect::Draw => {}
                    view::Effect::Control(code) => {
                        if code == EXIT || !view.passive {
                            command(generation, code);
                        }
                        continue;
                    }
                    view::Effect::Request(cmd) => {
                        if !matches!(cmd, Command::Browse | Command::Profile { .. }) {
                            view.retry();
                        }
                        action = Some(cmd)
                    }
                }
            }
            while let Some(cmd) = action.take() {
                if !allowed(view.passive, &cmd) {
                    continue 'worker;
                }
                serial += 1;
                let request = Request {
                    session,
                    serial,
                    query: if matches!(input, Input::Refresh) {
                        view.refresh_query()
                    } else {
                        view.request_query()
                    },
                    action: cmd,
                };
                if generation != EPOCH.load(Ordering::Acquire) {
                    continue 'worker;
                }
                if view.online
                    && matches!(request.action, Command::Watch(_))
                    && let Ok(mut slot) = EXIT_INTENT.lock()
                {
                    *slot = Some((generation, serial));
                }
                let Some(page) = archive::fetch(request) else {
                    mkx_log::log!("Overlay archive request failed");
                    command(generation, EXIT);
                    continue 'worker;
                };
                if generation != EPOCH.load(Ordering::Acquire) {
                    continue 'worker;
                }
                checked = Instant::now();
                let mut page = page;
                page.serial = 0;
                if matches!(input, Input::Refresh) && page == view.page && packet().is_some() {
                    continue 'worker;
                }
                view.update(page);
                action = view.single_account();
            }
            use mkx_archive::art::backdrop;
            let next_key = view
                .home()
                .then(|| backdrop::key(view.page.account_avatar.unwrap_or(0)));
            let need_strip = view.profile_visible() && menu_strip.is_none();
            let mode = backdrop::HomeMode::select(view.page.home_light, !view.page.reduce_motion);
            let source = next_key.map(|key| (key, mode));
            let change = source.is_some() && backdrop_key != source;
            let slot = mkx_archive::art::random_slot() as usize + 3;
            if change {
                // A close can invalidate this request before the replacement is read.
                backdrop_key = None;
                pictures.truncate(slot);
            }
            if let Some(packet) = view.draw(&mut composer, &pictures)
                && let Ok(mut slot) = FRAME.lock()
            {
                *slot = Some((generation, Arc::new(packet)));
            }
            let initial = pictures.is_empty();
            if initial {
                pictures = art();
                if pictures.is_empty() {
                    pictures.push(None);
                }
            }
            let need_brand = (view.profile_visible() || next_key.is_some())
                && pictures.len() == mkx_archive::art::random_slot() as usize + 1;
            if need_brand {
                let brand = std::env::current_exe().ok().and_then(|path| {
                    mkx_archive::art::brand(&path.ancestors().nth(3)?.join("Asset"))
                });
                append_brand(&mut pictures, brand);
            }
            if change && pictures.len() == slot && generation == EPOCH.load(Ordering::Acquire) {
                backdrop_key = source;
                let image = std::env::current_exe().ok().and_then(|path| {
                    backdrop::home(&path.ancestors().nth(3)?.join("Asset"), next_key?, mode)
                });
                let picture = |layer: backdrop::Layer| {
                    Arc::new(Picture {
                        width: layer.width,
                        height: layer.height,
                        rgba: layer.rgba,
                    })
                };
                // Preserve the profile strip at slot + 1. Both home textures
                // retain their identity across all frames of a transition.
                pictures.resize(slot + 3, None);
                if let Some(bg) = image {
                    pictures[slot] = Some(picture(bg.image));
                    pictures[slot + 2] = bg.dark.map(picture);
                }
            }
            if need_strip && generation == EPOCH.load(Ordering::Acquire) {
                menu_strip = Some(std::env::current_exe().ok().and_then(|path| {
                    let rgba = backdrop::menu_strip(&path.ancestors().nth(3)?.join("Asset"))?;
                    Some(Arc::new(Picture {
                        width: backdrop::WIDTH,
                        height: backdrop::STRIP_HEIGHT,
                        rgba,
                    }))
                }));
            }
            if (need_strip || change)
                && let Some(strip) = &menu_strip
                && pictures.len() >= slot
            {
                if pictures.len() <= slot + 1 {
                    pictures.resize(slot + 2, None);
                }
                pictures[slot + 1] = strip.clone();
            }
            if (initial || need_brand || change || need_strip)
                && generation == EPOCH.load(Ordering::Acquire)
                && let Some(packet) = view.draw(&mut composer, &pictures)
                && let Ok(mut slot) = FRAME.lock()
            {
                *slot = Some((generation, Arc::new(packet)));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_worker_filters_commands_before_dispatch() {
        assert!(allowed(true, &Command::Browse));
        assert!(allowed(
            true,
            &Command::Profile {
                generation: 0,
                step: 0
            }
        ));
        for action in [
            Command::Profile {
                generation: 1,
                step: 2,
            },
            Command::Watch(42),
            Command::Cancel { profile: false },
            Command::Favorite { id: 1, value: true },
            Command::Restore(42),
            Command::Group(true),
            Command::MineLeft(true),
            Command::Smooth(true),
            Command::Recording(2),
            Command::Shortcut(2),
            Command::Bind {
                hud: true,
                action: 1,
                key: 1,
            },
        ] {
            assert!(!allowed(true, &action));
            assert!(allowed(false, &action));
        }
    }

    #[test]
    fn late_present_does_not_arm_a_new_opening_or_replace_its_layout() {
        let old = EPOCH.load(Ordering::Acquire);
        let frame = Frame {
            screen: (1920, 1080),
            left: 460,
            top: 215,
            width: 1000,
            height: 650,
        };
        let current = old + 1;
        EPOCH.store(current, Ordering::Release);
        assert!(!painted(old, frame));
        assert_ne!(PRESENTED.load(Ordering::Acquire), current);
        let resized = Frame {
            screen: (3840, 2160),
            left: 920,
            top: 430,
            width: 2000,
            height: 1300,
        };
        assert!(painted(current, resized));
        assert!(!painted(old, frame));
        assert_eq!(*SIZE.lock().unwrap(), Some((current, resized)));
        assert_eq!(PRESENTED.load(Ordering::Acquire), current);
        *SIZE.lock().unwrap() = None;
        PRESENTED.store(old, Ordering::Release);
        EPOCH.store(old, Ordering::Release);
    }
}
