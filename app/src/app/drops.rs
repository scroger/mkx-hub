//! Winit reports each file separately. A Windows drop delivers all paths in
//! one callback, with no end marker and sometimes no preceding hover events.
use super::{EventResult, MainWindow, NoticeKind, Section, WindowEvent};
use mkx_locale::tr;
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

// Match the maximum loose selection accepted by the package reader.
const MAX_FILES: usize = 256;

#[derive(Debug, PartialEq)]
pub(super) enum Selection {
    Replay(PathBuf),
    #[cfg(feature = "mod-manager")]
    Mods(Vec<PathBuf>),
}

struct Drag {
    section: Section,
    epoch: i32,
    available: bool,
    can_import: bool,
    overflow: bool,
    hovered: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
}

fn replay(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
}

impl Drag {
    fn new(ui: &MainWindow) -> Self {
        Self {
            section: ui.get_section(),
            epoch: ui.get_mod_drag_epoch(),
            available: true,
            can_import: true,
            overflow: false,
            hovered: Vec::new(),
            dropped: Vec::new(),
        }
    }

    fn check(&mut self, ui: &MainWindow) {
        self.available &= ui.get_can_open()
            && !ui.get_switching()
            && ui.get_section() == self.section
            && ui.get_mod_drag_epoch() == self.epoch;
        self.can_import &= ui.get_manager_can_import();
    }

    fn add(&mut self, ui: &MainWindow, path: &PathBuf, hover: bool) {
        self.check(ui);
        let paths = if hover {
            &mut self.hovered
        } else {
            &mut self.dropped
        };
        if self.overflow || paths.contains(path) {
            return;
        }
        if paths.len() == MAX_FILES {
            self.overflow = true;
        } else {
            paths.push(path.clone());
        }
    }

    fn hint(&self, ui: &MainWindow) {
        let mods = cfg!(feature = "mod-manager")
            && self.section == Section::Mods
            && !self.hovered.iter().any(|p| replay(p));
        if !self.available || self.overflow || (mods && !self.can_import) {
            clear_hint(ui);
        } else {
            ui.set_drag_mods(mods);
            ui.set_drag_count(self.hovered.len().min(2) as i32);
        }
    }

    fn finish(mut self, ui: &MainWindow) -> Option<Selection> {
        self.check(ui);
        if !self.available {
            return None;
        }
        let warn = |text: &str| {
            ui.invoke_notify(NoticeKind::Warning, text.into());
            None
        };
        if self.overflow {
            return warn(tr!(
                "Слишком много файлов. Перетащите их частями.",
                "Too many files. Drop them in smaller groups."
            ));
        }
        if self.hovered.iter().any(|p| !self.dropped.contains(p)) {
            return warn(tr!(
                "Получены не все файлы. Перетащите весь набор ещё раз.",
                "Some files are missing. Drop the whole selection again."
            ));
        }
        let has_replay = self.dropped.iter().any(|p| replay(p));
        if has_replay && self.dropped.iter().any(|p| !replay(p)) {
            return warn(tr!(
                "Перетащите одну запись .mkxr отдельно от других файлов.",
                "Drop one .mkxr replay separately from other files."
            ));
        }
        #[cfg(feature = "mod-manager")]
        if self.section == Section::Mods && !has_replay {
            if !self.can_import {
                return warn(tr!(
                    "Перетащите файлы, когда кнопка «Добавить…» станет доступна.",
                    "Drop the files when the Add button is available."
                ));
            }
            return Some(Selection::Mods(self.dropped));
        }
        // Keep support for native and renamed recordings outside the Mods tab.
        if self.dropped.len() > 1 {
            return warn(tr!(
                "Перетащите одну запись за раз.",
                "Drop one replay at a time."
            ));
        }
        self.dropped.pop().map(Selection::Replay)
    }
}

fn clear_hint(ui: &MainWindow) {
    ui.set_drag_count(0);
    ui.set_drag_mods(false);
}

pub(super) fn handler(
    ui: &MainWindow,
    preview: impl Fn(&MainWindow, Selection) + 'static,
) -> impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static {
    let weak = ui.as_weak();
    let current = Rc::new(RefCell::new(None::<Drag>));
    let pending = current.clone();
    let flush = Rc::new(move |ui: &MainWindow| {
        if let Some(selection) = pending.take().and_then(|drag| drag.finish(ui)) {
            preview(ui, selection);
        }
    });
    let timer = Timer::default();
    move |_, event| {
        use WindowEvent::{Destroyed, DroppedFile, HoveredFile, HoveredFileCancelled};
        if !matches!(
            event,
            HoveredFile(_) | DroppedFile(_) | HoveredFileCancelled | Destroyed
        ) {
            return EventResult::Propagate;
        }
        let Some(ui) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        match event {
            HoveredFile(path) => {
                if timer.running() {
                    timer.stop();
                    flush(&ui);
                }
                let mut batch = current.borrow_mut();
                let drag = batch.get_or_insert_with(|| Drag::new(&ui));
                drag.add(&ui, path, true);
                drag.hint(&ui);
            }
            DroppedFile(path) => {
                clear_hint(&ui);
                current
                    .borrow_mut()
                    .get_or_insert_with(|| Drag::new(&ui))
                    .add(&ui, path, false);
                // Wait for this event loop turn to finish even after one file.
                // A later path could make this a mixed or incomplete selection.
                if !timer.running() {
                    let weak = ui.as_weak();
                    let flush = flush.clone();
                    timer.start(TimerMode::SingleShot, Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            flush(&ui);
                        }
                    });
                }
            }
            HoveredFileCancelled | Destroyed => {
                timer.stop();
                *current.borrow_mut() = None;
                clear_hint(&ui);
            }
            _ => {}
        }
        EventResult::Propagate
    }
}
