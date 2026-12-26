//! Read-only Frame Lab 1.0 telemetry. Only the overlay worker touches the
//! journal. The game thread publishes eligibility, Present borrows a packet.
use mkx_game::{
    hud::panel::{Composer, Panel, imgui::ImColor32},
    session::Session,
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

static NATIVE: OnceLock<bool> = OnceLock::new();
static SOURCE: OnceLock<(PathBuf, Session)> = OnceLock::new();
// Odd epochs are visible. A closed replay must never leak into the next.
static EPOCH: AtomicU64 = AtomicU64::new(0);
static PANEL: Mutex<Option<(u64, Arc<Panel>)>> = Mutex::new(None);

pub(crate) fn init(retail: &Path, session: Session) {
    let _ = NATIVE.set(mkx_game::mods::native_frame_lab(retail));
    if NATIVE.get() == Some(&false) {
        LAB_KEYS.store(original_keys(retail), Ordering::Release);
    }
    let _ = SOURCE.set((retail.join("MKXFrameLab.log"), session));
}
pub(crate) fn journal_enabled() -> bool {
    enabled() && NATIVE.get() == Some(&false)
}

// Export only the display permission. No game state is writable via this interface.
// SAFETY: this application-specific symbol has one definition in the plugin.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn MkxHubLocalReplayV1() -> i32 {
    i32::from(
        NATIVE.get() == Some(&true)
            && watching()
            && crate::ipc::is_connected()
            && !crate::overlay::live::visible(),
    )
}

pub(crate) fn enabled() -> bool {
    SOURCE.get().is_some()
}
pub(crate) fn watching() -> bool {
    EPOCH.load(Ordering::Acquire) % 2 == 1
}
pub(crate) fn set_playing(yes: bool) {
    if watching() != yes {
        EPOCH.fetch_add(1, Ordering::AcqRel);
    }
}
pub(crate) fn packet() -> Option<Arc<Panel>> {
    let e = EPOCH.load(Ordering::Acquire);
    if e.is_multiple_of(2) {
        return None;
    }
    let slot = PANEL.try_lock().ok()?;
    let (generation, p) = slot.as_ref()?;
    (*generation == e).then(|| p.clone())
}

#[derive(Default)]
struct Player {
    frames: Option<[u32; 4]>,
    contact: Option<(bool, i32)>,
}
fn parse(line: &str, players: &mut [Player; 2]) -> Option<()> {
    let mut words = line.split_once("] ")?.1.split_ascii_whitespace();
    let kind = words.next()?;
    let player = match words.next()? {
        "P1" => &mut players[0],
        "P2" => &mut players[1],
        _ => return None,
    };
    match kind {
        "move:" => {
            if words.next()? != "id" {
                return None;
            }
            let id = u32::from_str_radix(words.next()?, 16).ok()?;
            if id == u32::MAX || id == 0 {
                return None;
            }
            let mut values = [0; 4];
            for (v, key) in values
                .iter_mut()
                .zip(["startup", "active", "recovery", "total"])
            {
                if words.next()? != key {
                    return None;
                }
                *v = words.next()?.parse().ok()?;
                if *v > 9999 {
                    return None;
                }
            }
            player.frames = if values[0] == 0 || values[3] == 0 {
                None
            } else {
                Some(values)
            };
        }
        "adv:" => {
            let blocked = match words.next()? {
                "BLOCK" => true,
                "HIT" => false,
                _ => return None,
            };
            let v = words
                .find(|s| s.starts_with(['+', '-']))?
                .parse::<i32>()
                .ok()?;
            // Frame Lab can subtract frame zero during a round transition.
            // A knockdown may have a wake timestamp instead of defender free.
            let timestamp = |label: &str| {
                line.split_once(label)
                    .and_then(|(_, tail)| tail.split([',', ')']).next())
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| n != 0)
            };
            if !timestamp("attacker free @")
                || !(timestamp("defender free @") || timestamp("wake @"))
                || !(-9999..=9999).contains(&v)
                || line.trim_end().ends_with(" canceled")
            {
                player.contact = None;
                return Some(());
            }
            player.contact = Some((blocked, v));
        }
        _ => return None,
    }
    Some(())
}

#[derive(Default)]
pub(crate) struct Reader {
    epoch: u64,
    source: Option<File>,
    pending: Vec<u8>,
    players: [Player; 2],
    reported: bool,
}

impl Reader {
    pub(crate) fn poll(&mut self, composer: &mut Composer) {
        let Some((path, session)) = SOURCE.get() else {
            return;
        };
        let e = EPOCH.load(Ordering::Acquire);
        if e != self.epoch {
            *self = Self {
                epoch: e,
                ..Default::default()
            };
            if let Ok(mut p) = PANEL.lock() {
                *p = None;
            }
        }
        if e.is_multiple_of(2) {
            return;
        }
        if !session.frame_lab() {
            if let Ok(mut p) = PANEL.lock() {
                *p = None;
            }
            return;
        }
        if self.source.is_none() {
            let Ok(mut file) = File::options()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
            else {
                return;
            };
            if mkx_game::history_key::ensure_single_file(&file).is_err()
                || file.seek(SeekFrom::End(0)).is_err()
            {
                return;
            }
            self.source = Some(file);
            mkx_log::log!("Frame Lab replay: reading new events");
        }
        let Some(file) = self.source.as_mut() else {
            return;
        };
        let mut chunk = [0u8; 8192];
        let Ok(n) = file.read(&mut chunk) else {
            self.source = None;
            return;
        };
        if n == 0 {
            return;
        }
        self.pending.extend_from_slice(&chunk[..n]);
        let mut used = 0;
        let mut changed = false;
        for line in self.pending.split_inclusive(|c| *c == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            used += line.len();
            if let Ok(text) = std::str::from_utf8(line) {
                changed |= parse(text, &mut self.players).is_some();
            }
        }
        self.pending.drain(..used);
        if self.pending.len() > 4096 {
            self.pending.clear();
        }
        if !changed {
            return;
        }
        if !self.reported {
            mkx_log::log!("Frame Lab replay: first measurement");
            self.reported = true;
        }
        let en = mkx_locale::english();
        let data = composer.compose([3020, 1680], vec![], |ui| {
            let dl = ui.get_background_draw_list();
            let gold = ImColor32::from_rgb(220, 192, 132);
            let white = ImColor32::from_rgb(237, 237, 239);
            let grey = ImColor32::from_rgb(174, 180, 192);
            for (index, p) in self.players.iter().enumerate() {
                let x = index as f32 * 2160.;
                dl.add_rect(
                    [x, 1504.],
                    [x + 860., 1680.],
                    ImColor32::from_rgba(12, 13, 16, 216),
                )
                .filled(true)
                .rounding(10.)
                .build();
                dl.add_text(
                    [x + 22., 1518.],
                    gold,
                    if index == 0 {
                        "P1    /    FRAME LAB"
                    } else {
                        "P2    /    FRAME LAB"
                    },
                );
                if let Some((blocked, v)) = p.contact {
                    let label = match (en, blocked) {
                        (true, true) => "Block",
                        (true, false) => "Hit",
                        (false, true) => "Блок",
                        (false, false) => "Хит",
                    };
                    dl.add_text([x + 574., 1518.], white, format!("{label}  {v:+}"));
                }
                let labels = if en {
                    ["Startup", "Active", "Recovery", "Total"]
                } else {
                    ["Стартап", "Активные", "Возврат", "Всего"]
                };
                for (i, key) in labels.iter().enumerate() {
                    let col = x + 22. + i as f32 * 209.;
                    dl.add_text([col, 1572.], grey, key);
                    dl.add_text(
                        [col, 1619.],
                        white,
                        p.frames
                            .map_or_else(|| "—".into(), |values| values[i].to_string()),
                    );
                }
            }
        });
        if let Ok(mut p) = PANEL.lock() {
            *p = data.map(|data| (e, Arc::new(data)));
        }
    }
}

static LAB_KEYS: AtomicU64 = AtomicU64::new(0);

fn reserved() -> u32 {
    let mut keys = 1u32 << (crate::overlay::live::help_number() - 1);
    for number in crate::speed::numbers() {
        if (1..=12).contains(&number) {
            keys |= 1u32 << (number - 1);
        }
    }
    keys
}

// The separate core reports its configured virtual keys. Only the bitmask of
// hub shortcuts and overlay visibility goes back. No calls into third-party code.
// SAFETY: this application-specific symbol has one definition in the plugin.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn MkxHubFrameLabKeysV1(layout: u64) -> u32 {
    if NATIVE.get() != Some(&true) {
        return 0;
    }
    if LAB_KEYS.load(Ordering::Relaxed) != layout {
        LAB_KEYS.store(layout, Ordering::Release);
    }
    reserved() | (u32::from(crate::overlay::live::visible()) << 16)
}

pub(crate) fn shortcuts() -> Option<([u8; 5], u32, bool)> {
    if !enabled() {
        return None;
    }
    let native = NATIVE.get() == Some(&true);
    if !native {
        let name: Vec<_> = "MKXFrameLab.asi".encode_utf16().chain([0]).collect();
        // SAFETY: name is NUL-terminated. Only test presence, never use the handle.
        if unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(name.as_ptr()) }
            .is_null()
        {
            return None;
        }
    }
    let bytes = LAB_KEYS.load(Ordering::Acquire).to_le_bytes();
    if native && bytes == [0; 8] {
        return None;
    }
    let keys = bytes[..5].try_into().ok()?;
    Some((keys, if native { reserved() } else { 0 }, native))
}

fn original_keys(retail: &Path) -> u64 {
    let mut keys = [0x71u8, 0x72, 0x73, 0x74, 0x75, 0, 0, 0];
    let mut config = String::new();
    if let Ok(file) = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(retail.join("MKXFrameLab.ini"))
        && mkx_game::history_key::ensure_single_file(&file).is_ok()
        && file.take(16384).read_to_string(&mut config).is_ok()
    {
        let mut general = false;
        for line in config.lines().map(str::trim) {
            if line.starts_with('[') {
                general = line.eq_ignore_ascii_case("[General]");
            }
            if !general {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let Some(index) = ["MenuKey", "BoxesKey", "MeterKey", "PauseKey", "StepKey"]
                .iter()
                .position(|k| k.eq_ignore_ascii_case(name.trim()))
            else {
                continue;
            };
            let value = value.split(';').next().unwrap_or("").trim();
            if let Ok(key) = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))
                .map_or_else(|| value.parse(), |hex| u8::from_str_radix(hex, 16))
            {
                keys[index] = key;
            }
        }
    }
    u64::from_le_bytes(keys)
}
