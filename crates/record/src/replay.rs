//! One validation path for archive containers and game saves, regardless of filename.
use crate::{
    Meta, Mkxr, RecInfo, decode_save_file,
    mkxr::{MAGIC, MkxrError},
    parse_recording,
};
use mkx_locale::tr;
use std::io::Read;
use std::path::Path;

/// Total input budget including all chunks. Also bound reads if the file grows.
pub const MAX_FILE_SIZE: usize = 64 << 20;

#[derive(Debug)]
pub struct Replay {
    info: RecInfo,
    meta: Option<Meta>,
    match_data: Option<crate::match_data::MatchData>,
    pub(crate) body: Vec<u8>,
}

impl Replay {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::parse(&Self::read_bytes(path)?)
    }

    /// Bound both the initial size and concurrent growth before parsing.
    pub fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let stat = file.metadata().map_err(|e| e.to_string())?;
        if !stat.is_file() || stat.len() > MAX_FILE_SIZE as u64 {
            return Err(tr!(
                "Выберите файл записи размером до 64 МиБ.",
                "expected a recording file up to 64 MiB"
            )
            .into());
        }
        let mut bytes = Vec::with_capacity(stat.len() as usize);
        file.take(MAX_FILE_SIZE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 != stat.len() {
            return Err(tr!(
                "Файл записи изменился во время чтения.",
                "recording changed while reading"
            )
            .into());
        }
        Ok(bytes)
    }

    fn container(raw: &[u8]) -> Result<Option<Mkxr>, MkxrError> {
        if raw.len() > MAX_FILE_SIZE {
            return Err(MkxrError::TooLarge);
        }
        raw.starts_with(MAGIC)
            .then(|| Mkxr::from_bytes(raw))
            .transpose()
    }

    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let container = Self::container(raw).map_err(|e| e.to_string())?;
        Self::decode(raw, container)
    }

    /// Check the full recording before offering preview actions. Files can
    /// be inspected and archived even when the game is not installed.
    pub fn preview(raw: &[u8]) -> Result<Self, String> {
        let container = Self::container(raw).map_err(|e| match e {
            MkxrError::NewerFormat(..) | MkxrError::UnknownCritical(_) => {
                tr!(
                    "Для открытия этой записи нужна более новая версия MKX Hub.",
                    "A newer version of MKX Hub is required to open this replay."
                )
            }
            MkxrError::TooLarge => tr!(
                "Размер записи превышает допустимый предел.",
                "Recording exceeds the size limit."
            ),
            _ => tr!(
                "Файл MKXR повреждён. Попробуйте получить другую копию.",
                "Corrupt MKXR file. Try another copy."
            ),
        })?;
        let replay = Self::decode(raw, container).map_err(|_| {
            tr!(
                "Файл повреждён или не является записью MKX.",
                "Invalid or corrupt MKX recording."
            )
        })?;
        replay.playback_packages()?;
        Ok(replay)
    }

    fn decode(raw: &[u8], container: Option<Mkxr>) -> Result<Self, String> {
        let game = container.as_ref().map_or(raw, |m| m.game.as_slice());
        let body = decode_save_file(game).map_err(|e| e.to_string())?;
        let info = parse_recording(&body).map_err(|e| e.to_string())?;
        let (meta, match_data) = match container {
            Some(m) => (Some(m.meta), m.match_data),
            None => (None, None),
        };
        Ok(Self {
            info,
            meta,
            match_data,
            body,
        })
    }

    /// The only game build supported by the playback plugin.
    pub fn check_version(&self) -> Result<(), String> {
        if self.info.version != "0.308-05.126703.1" {
            return Err("unsupported recording version".into());
        }
        Ok(())
    }

    pub fn info(&self) -> &RecInfo {
        &self.info
    }

    pub fn local_match(&self) -> Option<crate::match_data::LocalMatch> {
        self.match_data()?.local_match()
    }

    pub fn match_data(&self) -> Option<&crate::match_data::MatchData> {
        self.match_data.as_ref()
    }

    /// Original game files carry no launcher player metadata.
    pub fn meta(&self) -> Option<&Meta> {
        self.meta.as_ref()
    }

    /// Release the game payload before handing the validated preview to the UI.
    pub fn into_preview(
        self,
    ) -> (
        RecInfo,
        Option<[crate::Player; 2]>,
        Option<crate::match_data::MatchData>,
    ) {
        (self.info, self.meta.map(|m| m.players), self.match_data)
    }

    /// Only the decoded recording determines game-facing names and version.
    pub fn into_playback(self) -> (RecInfo, Option<i64>, Vec<u8>) {
        let mut buffer = self.body;
        buffer.drain(..8);
        (
            self.info,
            self.meta.map(|m| m.saved_unix).filter(|time| *time > 0),
            buffer,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{recording::RecError, save::ue3_crc};

    // Synthetic framing and a single frame marker. Never send test data to MKX.
    const NATIVE: &[u8] = include_bytes!("../testdata/native-mirror.bin");

    #[test]
    fn detect_by_content_and_keep_both_sides() {
        let replay = Replay::parse(NATIVE).unwrap();
        assert!(replay.meta().is_none());
        assert_eq!(replay.info().fighters, ["test_a", "test_a"]);
        assert_eq!(replay.info().variations, ["test1", "test1"]);
        assert_eq!(replay.info().frames, 1);
        let mut container = Mkxr {
            game: NATIVE.to_vec(),
            meta: Meta::default(),
            match_data: None,
        };
        container.meta.info.fighters = vec!["incorrect".into()];
        let wrapped = Replay::parse(&container.to_bytes()).unwrap();
        assert!(wrapped.meta().is_some());
        assert_eq!(wrapped.info(), replay.info());
        assert_eq!(wrapped.into_playback().2, replay.into_playback().2);
        // Recomputing a container CRC must not mask a damaged game save.
        container.game[13] ^= 1;
        assert!(Replay::parse(&container.to_bytes()).is_err());
    }

    fn reseal(body: &mut [u8]) {
        let len = (body.len() - 8) as u32;
        let crc = ue3_crc(&body[8..]);
        body[..4].copy_from_slice(&crc.to_le_bytes());
        body[4..8].copy_from_slice(&len.to_le_bytes());
    }

    #[test]
    fn reject_invalid_inner_structure() {
        let original = decode_save_file(NATIVE).unwrap();
        let mut bad = original.clone();
        bad[0] ^= 1;
        assert_eq!(parse_recording(&bad), Err(RecError::BadChecksum));
        bad = original.clone();
        bad[4] ^= 1;
        assert_eq!(parse_recording(&bad), Err(RecError::BadLength));
        for n in [6, 7] {
            bad = original[..original.len() - 4 * (8 - n)].to_vec();
            reseal(&mut bad);
            assert_eq!(parse_recording(&bad), Err(RecError::TooFewStreams(n)));
        }
        bad = original.clone();
        bad.push(0);
        reseal(&mut bad);
        assert_eq!(parse_recording(&bad), Err(RecError::BadLength));
        bad = original.clone();
        bad[8..12].fill(255);
        reseal(&mut bad);
        assert_eq!(parse_recording(&bad), Err(RecError::StreamOutOfBounds(0)));
        bad = original.clone();
        bad[12] = 0;
        reseal(&mut bad);
        assert_eq!(parse_recording(&bad), Err(RecError::InvalidStartup));
        bad = original;
        let marker = bad.windows(4).position(|w| w == [4, 0, 255, 0]).unwrap();
        bad[marker] = 0;
        reseal(&mut bad);
        assert_eq!(parse_recording(&bad), Err(RecError::NoFrames));
    }

    #[test]
    fn preview_preserves_single_versus_mode() {
        use crate::match_data::{LiveRounds, LocalMatch};
        let native = include_bytes!("../testdata/native-preview.bin");
        assert_eq!(Replay::preview(native).unwrap().local_match(), None);
        let mut file = Mkxr::from_bytes(include_bytes!("../testdata/v1.0-basic.mkxr")).unwrap();
        file.game = native.to_vec();
        file.match_data = LiveRounds::default().finish(None, Some("GM_SINGLE_VERSUS_OFF"));
        let preview = Replay::preview(&file.to_bytes()).unwrap();
        assert_eq!(preview.local_match(), Some(LocalMatch::SingleVersus));
    }

    #[test]
    fn preview_requires_complete_streams_and_checks_the_actual_game_build() {
        // Synthetic files exercise the parser only. Never play these in MKX.
        let native = include_bytes!("../testdata/native-preview.bin");
        let other = include_bytes!("../testdata/native-unsupported.bin");
        let replay = Replay::preview(native).unwrap();
        assert_eq!(replay.info().arena, "Test");
        assert!(Replay::preview(NATIVE).is_err());
        assert_eq!(
            Replay::parse(other).unwrap().info().version,
            "0.308-05.126703.2"
        );
        assert!(Replay::preview(other).unwrap_err().contains("версии игры"));
        let mut file = Mkxr::from_bytes(include_bytes!("../testdata/v1.0-basic.mkxr")).unwrap();
        file.meta.info = replay.info().clone();
        file.game = other.to_vec();
        assert!(
            Replay::preview(&file.to_bytes())
                .unwrap_err()
                .contains("версии игры")
        );
        file.game = native.to_vec();
        let mut bytes = file.to_bytes();
        assert!(Replay::preview(&bytes).unwrap().meta().is_some());
        crate::mkxr::push_chunk(&mut bytes, b"NEXT", b"");
        assert!(
            Replay::preview(&bytes)
                .unwrap_err()
                .contains("новая версия MKX Hub")
        );
        *bytes.last_mut().unwrap() ^= 1;
        assert!(Replay::preview(&bytes).unwrap_err().contains("повреждён"));
    }

    #[test]
    fn version_gate_is_independent_of_meta() {
        let mut replay = Replay::parse(NATIVE).unwrap();
        replay.check_version().unwrap();
        replay.info.version = "0.0".into();
        assert!(replay.check_version().is_err());
    }

    #[test]
    fn fuzz_recording_structure_with_valid_checksums() {
        // Reproducible mutations past the outer integrity checks, including
        // changes to stream sizes, string lengths and frame markers.
        let original = decode_save_file(NATIVE).unwrap();
        let mut seed = 0x7a35_1e28_u32;
        for _ in 0..10_000 {
            let mut body = original.clone();
            for _ in 0..=seed % 5 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let index = 8 + seed as usize % (body.len() - 8);
                body[index] ^= (seed >> 24) as u8;
            }
            reseal(&mut body);
            if let Ok(info) = parse_recording(&body) {
                assert_eq!(info.fighters.len(), 2);
                assert!(info.frames > 0);
                assert!(!info.arena.is_empty());
            }
        }
    }

    #[test]
    fn reject_truncations_and_single_bit_damage() {
        for end in 0..NATIVE.len() {
            assert!(Replay::parse(&NATIVE[..end]).is_err());
            for bit in 0..8 {
                let mut damaged = NATIVE.to_vec();
                damaged[end] ^= 1 << bit;
                assert!(Replay::parse(&damaged).is_err());
            }
        }
    }
    // Change decoded stream contents in memory and recompute the inner CRC.
    // Summary parsing alone would still accept each of these changes.
    fn reject_damaged_playback(replay: &Replay) {
        let st = crate::recording::streams(&replay.body).unwrap();
        let mut start = 12;
        let mut mutations = vec![];
        for (i, data) in st.iter().enumerate() {
            match i {
                0 | 1 | 2 | 6 | 7 => mutations.push((start + data.len() - 1, 1u8)),
                4 | 5 if data.len() >= 12 => {
                    mutations.push((start + 3, 0xff));
                    // Same length, legal frame number, different button.
                    mutations.push((start + 8, data[8] ^ 1));
                }
                _ => {}
            }
            if matches!(i, 1 | 6 | 7) {
                mutations.push((start, 2));
            }
            if i == 6 {
                mutations.push((start + 1, 2));
            }
            if i == 2 {
                mutations.push((start, 0));
            }
            start += data.len() + 4;
        }
        for (at, value) in mutations {
            let mut body = replay.body.clone();
            body[at] = value;
            reseal(&mut body);
            let info = parse_recording(&body).unwrap();
            let bad = Replay {
                body,
                info,
                meta: None,
                match_data: None,
            };
            assert!(bad.playback_packages().is_err());
        }
    }

    /// Optional local corpus. No player data or machine-specific paths in the fixtures.
    #[test]
    #[ignore = "set MKX_REPLAY_DIRS to a path list of recording folders"]
    fn replay_corpus() {
        let dirs = std::env::var_os("MKX_REPLAY_DIRS").unwrap();
        let mut files = 0;
        let mut lengths = std::collections::BTreeSet::new();
        for dir in std::env::split_paths(&dirs) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !(name.ends_with(".mkxr")
                    || name.ends_with(".rec")
                    || name
                        .strip_prefix("recentrecording")
                        .is_some_and(|n| n.parse::<u8>().is_ok()))
                {
                    continue;
                }
                let raw = Replay::read_bytes(&path).unwrap();
                let replay = Replay::preview(&raw).unwrap();
                if let Some(asset) = std::env::var_os("MKX_ASSET_DIR") {
                    replay.check_playback(Path::new(&asset)).unwrap();
                }
                if files == 0 {
                    reject_damaged_playback(&replay);
                    // Simulate an incomplete installation without copying game assets.
                    let folder = tempfile::tempdir().unwrap();
                    let packages = replay.playback_packages().unwrap();
                    let missing = packages
                        .iter()
                        .copied()
                        .find(|p| p.to_ascii_lowercase().starts_with("char_"))
                        .unwrap();
                    for name in packages {
                        if !name.eq_ignore_ascii_case(missing) {
                            std::fs::write(folder.path().join(format!("{name}.xxx")), [1]).unwrap();
                        }
                    }
                    assert!(
                        replay
                            .check_playback(folder.path())
                            .unwrap_err()
                            .contains(missing)
                    );
                    for name in replay.playback_packages().unwrap() {
                        if name.eq_ignore_ascii_case(missing) {
                            std::fs::write(folder.path().join(format!("{name}.xxx")), [1]).unwrap();
                        }
                    }
                    replay.check_playback(folder.path()).unwrap();
                }
                replay.check_version().unwrap();
                let info = replay.info();
                assert_eq!(info.fighters.len(), 2);
                assert!(!info.arena.is_empty() && info.frames > 0);
                assert!(
                    info.variations
                        .iter()
                        .all(|v| crate::names::variation_name(v).is_some())
                );
                for i in 0..2 {
                    assert!(crate::names::side(info, i).is_some());
                }
                let game_len = if let Some(meta) = replay.meta() {
                    let stored = &meta.info;
                    assert_eq!(stored.version, info.version);
                    assert_eq!(stored.frames, info.frames);
                    assert_eq!(stored.arena, info.arena);
                    assert_eq!(stored.variations, info.variations);
                    if stored.fighters.len() == 1 {
                        // Early containers collapsed identical costumes.
                        assert!(info.fighters.iter().all(|f| f == &stored.fighters[0]));
                    } else {
                        assert_eq!(stored.fighters, info.fighters);
                    }
                    Mkxr::from_bytes(&raw).unwrap().game.len()
                } else {
                    raw.len()
                };
                assert_eq!(game_len, crate::save::HEADER_LEN + replay.body.len());
                lengths.insert(game_len);
                files += 1;
            }
        }
        assert!(files > 0 && lengths.len() > 1);
    }
}
