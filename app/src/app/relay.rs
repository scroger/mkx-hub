//! Launch-time WB relay selection. The desktop never handles game traffic.
use super::{MainWindow, NoticeKind, State};
use mkx_ipc::relay::{self, Preference, Server};
use mkx_locale::tr;
use slint::ComponentHandle;
use std::{cell::RefCell, io::Read, path::PathBuf, rc::Rc};

fn hosts_override() -> Option<bool> {
    let dir = PathBuf::from(std::env::var_os("SystemRoot")?);
    if !dir.is_absolute() {
        return None;
    }
    let f = std::fs::File::open(dir.join(r"System32\drivers\etc\hosts")).ok()?;
    let mut raw = Vec::new();
    f.take(1_048_577).read_to_end(&mut raw).ok()?;
    (raw.len() <= 1_048_576).then(|| relay::hosts_override(&raw))
}

fn show(ui: &MainWindow, pref: Preference) {
    ui.set_relay_index(match pref.server {
        Server::First => 0,
        Server::Custom => 1,
    });
    ui.set_relay_custom(
        pref.custom
            .map(|ip| ip.to_string())
            .unwrap_or_default()
            .into(),
    );
    ui.set_relay_address(
        pref.address()
            .map(|ip| ip.to_string())
            .unwrap_or_default()
            .into(),
    );
    ui.set_relay_enabled(pref.active().is_some());
    ui.set_relay_invalid(false);
    ui.set_relay_editing(false);
}

fn save(ui: &MainWindow, state: &Rc<RefCell<State>>, next: Preference) {
    if !ui.get_relay_editable() {
        return;
    }
    let mut st = state.borrow_mut();
    let previous = st.settings.relay;
    if previous != next {
        st.settings.relay = next;
        if let Err(e) = st.settings.save() {
            st.settings.relay = previous;
            drop(st);
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    format,
                    "Не удалось сохранить подключение. {e}",
                    "Could not save the connection settings. {e}"
                )
                .into(),
            );
            return;
        }
    }
    drop(st);
    show(ui, next);
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>, readable: bool) {
    let one = relay::preset();
    ui.set_relay_readable(readable);
    ui.set_relay_first(one.map(|ip| ip.to_string()).unwrap_or_default().into());
    show(ui, state.borrow().settings.relay);

    let weak = ui.as_weak();
    let _ = std::thread::Builder::new()
        .name("wb-route-hint".into())
        .spawn(move || {
            if hosts_override() == Some(true) {
                let _ = weak.upgrade_in_event_loop(|ui| ui.set_relay_hosts(true));
            }
        });

    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_toggle_relay(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_relay_editable() || (on && !ui.get_relay_can_enable()) {
            return;
        }
        let current = s.borrow().settings.relay;
        if let Some(next) = current.with_enabled(on) {
            save(&ui, &s, next);
        }
    });

    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_choose_relay(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_relay_editable() {
            return;
        }
        let current = s.borrow().settings.relay;
        let (server, ip) = match index {
            0 => (Server::First, None),
            1 => {
                let Some(ip) = relay::parse_ip(ui.get_relay_draft().as_str()) else {
                    ui.set_relay_invalid(true);
                    return;
                };
                (Server::Custom, Some(ip))
            }
            _ => return,
        };
        if let Some(next) = current.select(server, ip) {
            save(&ui, &s, next);
        }
    });
}
