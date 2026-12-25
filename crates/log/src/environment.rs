//! Strictly typed, optional report fields. No adapter descriptions
//! or device instance identifiers cross the reporting boundary.
use std::fmt::Write;
use std::sync::Mutex;

#[derive(Default, Copy, Clone)]
struct Environment {
    settings: Option<(bool, bool)>,
    mods: Option<u16>,
    graphics: Option<(u16, u16, Option<u64>, bool)>,
}

static CURRENT: Mutex<Environment> = Mutex::new(Environment {
    settings: None,
    mods: None,
    graphics: None,
});

pub fn preferences(overlay: bool, smooth: bool) {
    if let Ok(mut env) = CURRENT.lock() {
        env.settings = Some((overlay, smooth));
    }
}

pub fn mod_count(count: Option<usize>) {
    if let Ok(mut env) = CURRENT.lock() {
        env.mods = count.and_then(|n| n.try_into().ok());
    }
}

pub fn reset_graphics() {
    if let Ok(mut env) = CURRENT.lock() {
        env.graphics = None;
    }
}

pub fn graphics(vendor: u16, device: u16, driver: Option<u64>, windowed: bool) {
    // May run on the game's presentation thread.
    if let Ok(mut env) = CURRENT.try_lock() {
        env.graphics = Some((vendor, device, driver, windowed));
    }
}

pub(super) fn append(text: &mut String) {
    if let Ok(env) = CURRENT.try_lock().map(|v| *v) {
        env.append(text);
    }
}

impl Environment {
    fn append(self, text: &mut String) {
        if let Some((overlay, smooth)) = self.settings {
            let _ = write!(text, "\noverlay_enabled={overlay}\nsmooth_scenes={smooth}");
        }
        if let Some(count) = self.mods {
            let _ = write!(text, "\nasi_count={count}");
        }
        super::loader::append(text);
        super::paths::append(text);
        if let Some((vendor, device, driver, windowed)) = self.graphics {
            let _ = write!(text, "\ngpu={vendor:04x}:{device:04x}");
            if let Some(v) = driver {
                let _ = write!(
                    text,
                    "\ndriver={:04x}-{:04x}-{:04x}-{:04x}",
                    v >> 48,
                    (v >> 32) as u16,
                    (v >> 16) as u16,
                    v as u16
                );
            }
            text.push_str(if windowed {
                "\ndisplay=windowed"
            } else {
                "\ndisplay=exclusive"
            });
        }
    }
}

fn hex_parts(value: &str, sep: char, count: usize) -> bool {
    let mut parts = value.split(sep);
    (0..count).all(|_| {
        parts
            .next()
            .is_some_and(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    }) && parts.next().is_none()
}

pub(super) fn consume(lines: &mut std::iter::Peekable<std::str::Split<'_, char>>) -> bool {
    if lines
        .next_if(|s| matches!(*s, "overlay_enabled=true" | "overlay_enabled=false"))
        .is_some()
        && !matches!(
            lines.next(),
            Some("smooth_scenes=true" | "smooth_scenes=false")
        )
    {
        return false;
    }
    if let Some(v) = lines.next_if(|s| s.starts_with("asi_count=")) {
        let v = &v["asi_count=".len()..];
        if !v.parse::<u16>().is_ok_and(|n| n.to_string() == v) {
            return false;
        }
    }
    if let Some(line) = lines.next_if(|s| s.starts_with("loader="))
        && !super::loader::valid(&line["loader=".len()..])
    {
        return false;
    }
    if !super::paths::consume(lines) {
        return false;
    }
    if let Some(gpu) = lines.next_if(|s| s.starts_with("gpu=")) {
        if !hex_parts(&gpu[4..], ':', 2) {
            return false;
        }
        if let Some(v) = lines.next_if(|s| s.starts_with("driver="))
            && !hex_parts(&v[7..], '-', 4)
        {
            return false;
        }
        if !matches!(lines.next(), Some("display=windowed" | "display=exclusive")) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_structured_environment_is_shareable() {
        let mut text = String::from(
            "MKX Hub recording error v1\ntime=2026-12-21 01:10:01.010\ncomponent=Plugin\nversion=0.1.0\noperation=ArchiveWrite\nplatform=windows-x64-26100",
        );
        Environment {
            settings: Some((true, false)),
            mods: Some(3),
            graphics: Some((0x10de, 0x2204, Some(0x001f0000000f1234), true)),
        }
        .append(&mut text);
        text.push_str("\nstate=game\noverlay=open\n");
        assert!(crate::shareable(&text));
        let with_loader = text.replace("asi_count=3", "asi_count=3\nloader=missing");
        assert!(crate::shareable(&with_loader));
        assert!(!crate::shareable(
            &with_loader.replace("missing", r"C:\Users\Ivan")
        ));
        assert!(!crate::shareable(
            &with_loader.replace("missing", "missing\nloader=unavailable")
        ));
        for (src, bad) in [
            ("10de:2204", "Ivan"),
            ("001f-0000-000f-1234", "192.0.2.1"),
            ("windowed", "player"),
            ("asi_count=3", "asi_count=76561198000000000"),
            ("asi_count=3", "asi_count=3\nasi_count=1"),
            ("smooth_scenes=false", r"C:\Users\Ivan\test.asi"),
            ("overlay_enabled=true", "overlay_enabled=1"),
        ] {
            assert!(!crate::shareable(&text.replace(src, bad)));
        }
        let mut other = String::from("windows-x64");
        Environment {
            graphics: Some((1, 2, None, false)),
            ..Environment::default()
        }
        .append(&mut other);
        assert!(super::super::context::valid(&other));
        assert!(!super::super::context::valid(
            &other.replace("gpu=0001:0002\n", "")
        ));
    }
}
