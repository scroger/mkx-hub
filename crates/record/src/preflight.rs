//! Playback-only checks for the supported PC build. Preserve the ability to
//! inspect archive summaries independently of the installed game.
use crate::{RecInfo, Replay, recording::split_streams};
use mkx_locale::tr;
use std::path::Path;

const END: [u8; 4] = 0xff000du32.to_le_bytes();
const AUDIO: u32 = 0xff0014;

// Capacities of the supported PC recorder's bounded writers, including
// the end marker when present. Input streams 4/5 grow separately and are
// checked against the exact per-frame input changes instead.
const KIB: usize = 1024;
const BOUNDED_STREAMS: [(usize, usize); 6] = [
    (0, 32 * KIB),
    (1, 32 * KIB),
    (2, 1024 * KIB),
    (3, 32 * KIB),
    (6, 3072 * KIB),
    (7, 32 * KIB),
];

fn word(data: &mut &[u8]) -> Option<u32> {
    let (bytes, tail) = data.split_first_chunk::<4>()?;
    *data = tail;
    Some(u32::from_le_bytes(*bytes))
}

fn name<'a>(data: &mut &'a [u8]) -> Option<&'a str> {
    let size = word(data)? as usize;
    if size == 0 {
        return Some("");
    }
    if size > 128 {
        return None;
    }
    let bytes = data.split_off(..size)?.strip_suffix(&[0])?;
    if !bytes
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

fn packages<'a>(mut data: &'a [u8], info: &RecInfo) -> Option<Vec<&'a str>> {
    let version = word(&mut data)? as usize;
    if data.split_off(..version)?.strip_suffix(&[0])? != info.version.as_bytes() {
        return None;
    }
    data = data.get(8..)?;
    if !name(&mut data)?.eq_ignore_ascii_case(&format!("bgnd_{}", info.arena)) {
        return None;
    }
    name(&mut data)?;
    for fighter in &info.fighters {
        word(&mut data)?;
        if !name(&mut data)?.eq_ignore_ascii_case(&format!("char_{fighter}")) {
            return None;
        }
    }
    let mut traits = info.variations.iter();
    for _ in 0..2 {
        word(&mut data)?;
        let value = name(&mut data)?;
        if !value.is_empty() && !value.eq_ignore_ascii_case(&format!("trait_{}", traits.next()?)) {
            return None;
        }
    }
    if traits.next().is_some() {
        return None;
    }
    word(&mut data)?;
    name(&mut data)?;
    word(&mut data)?;
    // Optional nonzero selector before the zero separator and package lists.
    if word(&mut data)? != 0 && word(&mut data)? != 0 {
        return None;
    }
    let mut files = Vec::new();
    for _ in 0..22 {
        let count = word(&mut data)? as usize;
        if count > 256 - files.len() {
            return None;
        }
        for _ in 0..count {
            let file = name(&mut data)?;
            if file.is_empty() {
                return None;
            }
            files.push(file);
        }
    }
    if data.len() < 40 {
        return None;
    }
    let has = |file: &str| files.iter().any(|f| f.eq_ignore_ascii_case(file));
    // A selected costume can resolve to a different package (e.g. Leatherface).
    // Compare the fighter identity, then require the actual costume's scripts.
    for f in &info.fighters {
        let found = files.iter().any(|file| {
            let lower = file.to_ascii_lowercase();
            lower.strip_prefix("char_").is_some_and(|costume| {
                crate::names::fighter_script(costume) == crate::names::fighter_script(f)
                    && has(&format!("{file}_ScriptAssets"))
            })
        });
        if !found {
            return None;
        }
    }
    for v in &info.variations {
        if !has(&format!("trait_{v}_ScriptAssets")) {
            return None;
        }
    }
    for suffix in ["", "_MapAssets", "_ScriptAssets"] {
        if !has(&format!("bgnd_{}{suffix}", info.arena)) {
            return None;
        }
    }
    Some(files)
}

// Streams 4 and 5 record changes only. Stream 2 stores the current
// buttons on each frame. Both writers clear the two reserved bits.
struct Pad<'a> {
    events: &'a [u8],
    current: u32,
}

impl Pad<'_> {
    fn matches(&mut self, frame: u32, bits: u32) -> bool {
        if self.current == bits {
            return true;
        }
        self.current = bits;
        // The middle word is a controller snapshot. It can differ from
        // the preceding frame, even when both streams are intact.
        word(&mut self.events) == Some(frame)
            && word(&mut self.events).is_some_and(|previous| (previous | bits) & 0x300 == 0)
            && word(&mut self.events) == Some(bits)
    }
}

fn frames(mut data: &[u8], inputs: [&[u8]; 2]) -> Option<(u32, bool)> {
    let mut tick = 0;
    let mut pads = inputs.map(|events| Pad { events, current: 0 });
    let mut valid = true;
    // Supported build writes 22 startup checkpoints before pad input.
    for _ in 0..22 {
        if word(&mut data)? != 0xff0007 {
            return None;
        }
        word(&mut data)?;
    }
    while !data.is_empty() {
        match word(&mut data)? {
            AUDIO => {
                // Three tagged values: element count, table ID and u16 entries.
                let count = word(&mut data)? as usize;
                if word(&mut data)? != AUDIO {
                    return None;
                }
                word(&mut data)?;
                if word(&mut data)? != AUDIO {
                    return None;
                }
                data = data.get(count.checked_mul(2)?..)?;
            }
            0xff0010 => {
                // Input changes are zero-based, TickCounter is one-based.
                valid &= pads[0].matches(tick, word(&mut data)?);
                let mut tag = word(&mut data)?;
                if tag == 0xff0011 {
                    valid &= pads[1].matches(tick, word(&mut data)?);
                    tag = word(&mut data)?;
                }
                tick += 1;
                if tag != 0xff0004 || word(&mut data)? != tick || word(&mut data)? != 0xff0006 {
                    return None;
                }
                word(&mut data)?;
            }
            _ => return None,
        }
    }
    Some((tick, valid && pads.iter().all(|pad| pad.events.is_empty())))
}

// Both archives contain untagged one-byte and little-endian four-byte
// booleans. Rollback may leave different histories in the two streams.
fn settings(data: &[u8]) -> bool {
    !data.is_empty() && data.iter().all(|&b| b <= 1)
}

// The player-one and rollback flags precede variable-width, untagged
// events. Do not treat subsequent input or timing bytes as flags.
fn event_prefix(data: &[u8]) -> bool {
    matches!(data, [0..=1, 0..=1, ..])
}

impl Replay {
    /// Return the bounded list of package names from the game data, never META.
    pub fn playback_packages(&self) -> Result<Vec<&str>, String> {
        self.check_version().map_err(|_| {
            tr!(
                "Запись сделана в неподдерживаемой версии игры.",
                "This replay was recorded with an unsupported game version."
            )
        })?;
        let mut st = split_streams(&self.body).map_err(|e| e.to_string())?;
        for (index, capacity) in BOUNDED_STREAMS {
            if st[index].len() > capacity {
                return Err(tr!(
                    format,
                    "Поток {index} превышает допустимый размер для этой версии MKX.",
                    "Stream {index} exceeds the size limit for this version of MKX."
                ));
            }
        }
        for i in [0, 1, 2, 6, 7] {
            st[i] = st[i].strip_suffix(&END).ok_or_else(|| {
                tr!(
                    format,
                    "Нет конца потока {i}.",
                    "Missing end of stream {i}."
                )
            })?;
        }
        for i in [1, 7] {
            if !settings(st[i]) {
                return Err(tr!(
                    format,
                    "Повреждены флаги настроек в потоке {i}.",
                    "Invalid settings flags in stream {i}."
                ));
            }
        }
        if !event_prefix(st[6]) {
            return Err(tr!(
                "Повреждено начало потока событий матча.",
                "Invalid start of match event stream."
            )
            .into());
        }
        let info = self.info();
        let Some((_, valid_inputs)) =
            frames(st[2], [st[4], st[5]]).filter(|&(ticks, _)| ticks == info.frames)
        else {
            return Err(tr!(
                "Нарушена последовательность кадров.",
                "Invalid frame sequence."
            )
            .into());
        };
        if !st[3].len().is_multiple_of(4) || !valid_inputs {
            return Err(tr!(
                "Повреждены данные загрузки или ввода игроков.",
                "Corrupt loading or player input data."
            )
            .into());
        }
        packages(st[0], info).ok_or_else(|| {
            tr!(
                "Повреждены стартовые данные или список ресурсов.",
                "Corrupt initial data or asset list."
            )
            .into()
        })
    }

    /// Check on the worker thread before launching and again at the point of use.
    pub fn check_playback(&self, asset: &Path) -> Result<(), String> {
        let files = self.playback_packages()?;
        check_files(&files, asset)
    }
}

fn package_exists(asset: &Path, name: &str) -> Result<bool, String> {
    let path = asset.join(format!("{name}.xxx"));
    match path.metadata() {
        Ok(m) if !m.is_file() => Err(tr!(
            format,
            "Вместо файла {name}.xxx обнаружена папка.",
            "Found a folder instead of {name}.xxx."
        )),
        Ok(m) if m.len() == 0 => Err(tr!(
            format,
            "Файл {name}.xxx пуст. Проверьте целостность файлов игры.",
            "{name}.xxx is empty. Verify the game files."
        )),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(tr!(
            format,
            "Не удалось проверить {name}.xxx. {e}",
            "Could not check {name}.xxx. {e}"
        )),
    }
}

fn check_files(files: &[&str], asset: &Path) -> Result<(), String> {
    for &file in files {
        check_package(file, |name| package_exists(asset, name))?;
    }
    Ok(())
}

fn check_package(file: &str, present: impl Fn(&str) -> Result<bool, String>) -> Result<(), String> {
    let mut problem = match present(file) {
        Ok(true) => return Ok(()),
        result => result.err(),
    };
    if file
        .get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("SND_SPEECH_"))
    {
        for lang in ["ENG", "ESP", "FRA", "GER", "ITA", "POR", "SPA"] {
            match present(&format!("{file}_{lang}")) {
                Ok(true) => return Ok(()),
                Err(e) if problem.is_none() => problem = Some(e),
                _ => {}
            }
        }
    }
    Err(problem.unwrap_or_else(|| {
        tr!(
            format,
            "Не найден ресурс {file}. Проверьте файлы игры и установленные дополнения.",
            "Missing asset {file}. Check your game files and installed DLC."
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn audio_payload_and_cpu_input_do_not_break_alignment() {
        let mut bytes = words(&[0xff0007, 1]).repeat(22);
        let startup = bytes.len();
        bytes.extend(words(&[
            0xff0010, 0, 0xff0011, 0, 0xff0004, 1, 0xff0006, 123,
        ]));
        bytes.extend(words(&[AUDIO, 1, AUDIO, 0, AUDIO]));
        bytes.extend([0, 0]);
        bytes.extend(words(&[0xff0010, 0, 0xff0004, 2, 0xff0006, 4321]));
        let check = |data: &[u8]| frames(data, [&[], &[]]);
        assert_eq!(check(&bytes), Some((2, true)));
        for n in 1..24 {
            assert_eq!(check(&bytes[..bytes.len() - n]), None);
        }
        bytes[startup + 20] = 2;
        assert_eq!(check(&bytes), None);
        bytes[startup + 20] = 1;
        bytes[startup + 36..startup + 40].fill(255);
        assert_eq!(check(&bytes), None);
    }

    #[test]
    fn input_changes_must_match_each_players_frame_and_buttons() {
        let mut bytes = words(&[0xff0007, 1]).repeat(22);
        for (tick, a, b) in [(1, 8, 0), (2, 8, 4), (3, 0, 4)] {
            bytes.extend(words(&[
                0xff0010, a, 0xff0011, b, 0xff0004, tick, 0xff0006, 123,
            ]));
        }
        let check = |a: &[u8], b: &[u8]| frames(&bytes, [a, b]) == Some((3, true));
        let a = words(&[0, 0, 8, 2, 0x80000, 0]);
        let b = words(&[1, 0, 4]);
        assert!(check(&a, &b));
        assert!(!check(&b, &a));
        for n in 0..a.len() {
            assert!(!check(&a[..n], &b));
        }
        for event in [
            [0, 0, 4], // earlier but still in bounds
            [2, 0, 4],
            [1, 0, 8], // different button
            [1, 0x100, 4],
        ] {
            assert!(!check(&a, &words(&event)));
        }
        for extra in [vec![0], b.clone(), words(&[3, 4, 0])] {
            assert!(!check(&a, &[b.clone(), extra].concat()));
        }
    }

    #[test]
    fn cpu_frames_accept_only_the_human_players_events() {
        let mut bytes = words(&[0xff0007, 1]).repeat(22);
        bytes.extend(words(&[0xff0010, 2, 0xff0004, 1, 0xff0006, 123]));
        let press = words(&[0, 0, 2]);
        assert_eq!(frames(&bytes, [&press, &[]]), Some((1, true)));
        assert_eq!(frames(&bytes, [&press, &press]), Some((1, false)));
        bytes[22 * 8 + 5] = 2;
        assert_eq!(
            frames(&bytes, [&words(&[0, 0, 0x202]), &[]]),
            Some((1, false))
        );
    }

    #[test]
    fn reject_invalid_resource_paths() {
        for bad in [b"../x".as_slice(), b"a\\b", b"a:b", b"a\0b"] {
            let mut field = words(&[bad.len() as u32 + 1]);
            field.extend(bad);
            field.push(0);
            assert!(name(&mut field.as_slice()).is_none());
        }
    }

    #[test]
    fn localized_voice_and_missing_package() {
        let folder = tempfile::tempdir().unwrap();
        let asset = folder.path();
        let files = ["bgnd_Pit", "CHAR_Goro_A", "SND_SPEECH_KANO"];
        std::fs::write(asset.join("bgnd_Pit.xxx"), [1]).unwrap();
        let costume = asset.join("CHAR_Goro_A.xxx");
        assert!(
            check_files(&files, asset)
                .unwrap_err()
                .contains("Не найден ресурс CHAR_Goro_A")
        );
        std::fs::write(&costume, []).unwrap();
        assert!(check_files(&files, asset).unwrap_err().contains("пуст"));
        std::fs::write(&costume, [1]).unwrap();
        assert!(
            check_files(&files, asset)
                .unwrap_err()
                .contains("SND_SPEECH_KANO")
        );
        std::fs::write(asset.join("SND_SPEECH_KANO_ENG.xxx"), []).unwrap();
        assert!(
            check_files(&files, asset)
                .unwrap_err()
                .contains("ENG.xxx пуст")
        );
        std::fs::write(asset.join("SND_SPEECH_KANO_FRA.xxx"), [1]).unwrap();
        check_files(&files, asset).unwrap();
        std::fs::create_dir(asset.join("test.xxx")).unwrap();
        assert!(check_files(&["test"], asset).unwrap_err().contains("папка"));
    }

    #[test]
    fn report_access_errors_even_if_other_voice_files_are_absent() {
        let denied = |name: &str| {
            if name.ends_with("_ENG") {
                Err("access denied".to_string())
            } else {
                Ok(false)
            }
        };
        assert_eq!(
            check_package("SND_SPEECH_KANO", denied).unwrap_err(),
            "access denied"
        );
    }

    #[test]
    fn settings_can_differ_and_events_are_not_all_flags() {
        assert!(settings(&[1]));
        assert!(settings(&[1, 1, 1, 0, 0, 0, 1, 0, 0, 0]));
        assert!(!settings(&[]));
        assert!(!settings(&[0, 0, 2, 0, 0, 0]));
        assert!(event_prefix(&[0, 1, 0xff, 0x24]));
        assert!(event_prefix(&[1, 1, 0, 0]));
        assert!(!event_prefix(&[1]));
        assert!(!event_prefix(&[2, 1]));
        assert!(!event_prefix(&[0, 2]));
    }

    #[test]
    fn bounded_streams_include_the_terminator_but_not_the_length_prefix() {
        let source = Replay::preview(include_bytes!("../testdata/native-preview.bin")).unwrap();
        let data = split_streams(&source.body).unwrap();
        for (index, max) in BOUNDED_STREAMS {
            // Keep every framing word and CRC valid, including the marker in
            // stream 6. The archive summary must remain readable.
            for len in [max, max + if index == 3 { 4 } else { 1 }] {
                let mut replay =
                    Replay::parse(include_bytes!("../testdata/native-preview.bin")).unwrap();
                let mut body = vec![0; 8];
                for (n, stream) in data.iter().enumerate() {
                    let size = if n == index { len } else { stream.len() };
                    body.extend_from_slice(&(size as u32).to_le_bytes());
                    let tail = if n == index && n != 3 { 4 } else { 0 };
                    body.extend_from_slice(&stream[..stream.len() - tail]);
                    body.resize(body.len() + (size - stream.len()), 0);
                    body.extend_from_slice(&stream[stream.len() - tail..]);
                }
                let length = (body.len() - 8) as u32;
                let crc = crate::save::ue3_crc(&body[8..]);
                body[..4].copy_from_slice(&crc.to_le_bytes());
                body[4..8].copy_from_slice(&length.to_le_bytes());
                assert_eq!(crate::parse_recording(&body).unwrap(), *source.info());
                replay.body = body;
                let result = replay.playback_packages();
                if len > max {
                    assert!(result.unwrap_err().contains(&format!(" {index} ")));
                } else if index != 2 {
                    result.unwrap();
                } else {
                    // Padding is not a valid extra frame, even when it fits.
                    assert!(result.unwrap_err().contains("кадров"));
                }
            }
        }
    }

    #[test]
    fn summary_alone_is_not_playable() {
        let replay = Replay::parse(include_bytes!("../testdata/native-mirror.bin")).unwrap();
        assert!(replay.playback_packages().is_err());
    }
}
