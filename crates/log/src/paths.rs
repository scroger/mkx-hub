//! Paths are optional. Never infer them by scanning arbitrary log text.
use std::path::Path;
use std::sync::Mutex;

static MODS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const MAX_MODS: usize = 8;
const PROFILE: &str = "%USERPROFILE%";

fn normal(part: &str) -> bool {
    !part.is_empty()
        && !part.ends_with(['.', ' '])
        && !part.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !part
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

pub(super) fn valid(value: &str) -> bool {
    if value.len() > 1024 {
        return false;
    }
    let mut parts = value.split('\\');
    parts.next() == Some(PROFILE) && parts.all(normal)
}

fn masked(profile: &str, path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let profile = profile.replace('/', "\\");
    let profile = profile.trim_end_matches('\\');
    if !profile.as_bytes().first()?.is_ascii_alphabetic()
        || profile.get(1..3) != Some(":\\")
        || !profile[3..].split('\\').all(normal)
    {
        return None;
    }
    let mut rest = path.trim_end_matches('\\').split('\\');
    for component in profile.split('\\') {
        if rest.next()?.to_lowercase() != component.to_lowercase() {
            return None;
        }
    }
    let mut value = PROFILE.to_string();
    for component in rest {
        value.push('\\');
        value.push_str(component);
    }
    valid(&value).then_some(value)
}

pub(super) fn recording(path: &Path) -> Option<String> {
    masked(&std::env::var("USERPROFILE").ok()?, path.to_str()?)
}

fn asi(name: &str) -> bool {
    name.len() <= 160
        && normal(name)
        && name
            .get(name.len().saturating_sub(4)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".asi"))
}

pub fn mods<'a>(paths: impl Iterator<Item = &'a Path>) {
    let names = paths
        .filter_map(|p| p.file_name()?.to_str())
        .filter(|s| asi(s))
        .take(MAX_MODS)
        .map(String::from)
        .collect();
    if let Ok(mut guard) = MODS.lock() {
        *guard = names;
    }
}

pub(super) fn append(text: &mut String) {
    if let Ok(names) = MODS.try_lock() {
        for name in names.iter() {
            text.push_str("\nasi=");
            text.push_str(name);
        }
    }
}

pub(super) fn consume(lines: &mut std::iter::Peekable<std::str::Split<'_, char>>) -> bool {
    for _ in 0..MAX_MODS {
        let Some(line) = lines.next_if(|s| s.starts_with("asi=")) else {
            break;
        };
        if !asi(&line[4..]) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mask_only_complete_profile_and_keep_file_names() {
        let profile = r"C:\Users\Ivan";
        assert_eq!(
            masked(profile, r"c:/users/IVAN/Downloads/Игрок 1.mkxr").as_deref(),
            Some(r"%USERPROFILE%\Downloads\Игрок 1.mkxr")
        );
        assert_eq!(
            masked(profile, r"\\?\C:\Users\Ivan\Downloads\match.mkxr").as_deref(),
            Some(r"%USERPROFILE%\Downloads\match.mkxr")
        );
        for bad in [
            r"C:\Users\Ivanov\file",
            r"C:\Users\Ivan\..\Other",
            r"\\server\share",
            "C:/Users/Ivan/a\nasi=mod.asi",
        ] {
            assert!(masked(profile, bad).is_none());
        }
        assert!(asi("Игрок.ASI"));
        assert!(!asi(r"C:\Users\Ivan\test.asi"));
        assert!(!asi("a\nx.asi"));
    }

    #[test]
    fn report_accepts_only_masked_paths_and_bounded_mod_names() {
        let text = "MKX Hub recording error v1\ntime=2026-12-21 01:10:01.010\ncomponent=Plugin\nversion=0.1.0\noperation=ScoreWrite\npath=%USERPROFILE%\\Downloads\\Player.mkxr\nplatform=windows-x64\nasi_count=1\nasi=Player.asi\n";
        assert!(crate::shareable(text));
        for bad in [
            r"C:\Users\Ivan",
            r"%USERPROFILE%\..",
            r"\\server\share",
            "%USERPROFILE%\nextra=x",
        ] {
            assert!(!crate::shareable(&text.replace(PROFILE, bad)));
        }
        assert!(!crate::shareable(
            &text.replace("Player.asi", r"..\mod.asi")
        ));
        assert!(!crate::shareable(
            &text.replace("asi=Player.asi\n", &"asi=mod.asi\n".repeat(9))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn archive_location_round_trips_on_windows() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = std::env::var("USERPROFILE").unwrap();
        let path = Path::new(&profile).join("Downloads").join("Player.mkxr");
        crate::RecordingError::ScoreWrite
            .save_at(tmp.path(), Some(&path))
            .unwrap();
        let report = crate::latest_report(tmp.path()).unwrap();
        assert!(
            report
                .text
                .contains(r"path=%USERPROFILE%\Downloads\Player.mkxr")
        );
        assert!(!report.text.contains(&profile));
        assert!(crate::shareable(&report.text));
    }
}
