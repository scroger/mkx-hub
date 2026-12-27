//! Recording archive: `.mkxr` files in a folder.
//! Match history survives changes to the recording directory.
#![forbid(unsafe_code)]

pub mod art;
pub mod career;
mod history;
mod index;
mod integrity;
#[cfg(windows)]
pub use integrity::{
    Problem as HistoryProblem, enable as protect_history, problem as history_problem,
    verify_migration,
};
mod trash;
pub use history::{MatchOrigin, observe};
pub use trash::{HistoryUnavailable, Recording, Restore, disconnected};
pub mod modes;
pub mod profiles;
mod publish;
pub mod recent;
pub mod relocate;
pub mod search;
pub mod sets;
pub mod statistics;
pub use index::{Snapshot, sync, sync_in};
pub use publish::{Capture, Editor, PlaybackTarget, Saved, capture, import, import_in};

use mkx_record::{Meta, Mkxr};
use std::path::{Path, PathBuf};

/// One archived match.
#[derive(Debug, Clone)]
pub struct Entry {
    pub game_len: u32,
    pub recording: Recording,
    pub match_id: Option<i64>,
    pub origin: MatchOrigin,
    /// Local participant slot for a live KOTH observation. In memory only.
    pub hill_side: Option<u8>,
    pub duplicates: Vec<PathBuf>,
    /// Additional (Steam ID, nickname) pairs from copies of this match.
    pub aliases: Vec<(String, String)>,
    pub meta: Meta,
    pub match_data: Option<mkx_record::match_data::MatchData>,
}

impl Entry {
    pub fn path(&self) -> Option<&Path> {
        match &self.recording {
            Recording::Available(p) => Some(p),
            _ => None,
        }
    }

    pub fn local_match(&self) -> Option<mkx_record::match_data::LocalMatch> {
        self.match_data.as_ref()?.local_match()
    }
}

fn read_entry(path: PathBuf) -> Option<Entry> {
    let file = std::fs::File::open(&path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut r = std::io::BufReader::new(file);
    let mut summary = Mkxr::read_index(&mut r, size).ok()?;
    // Older writers collapsed identical costumes in mirror matches.
    if summary.meta.info.fighters.len() == 1
        && let Ok(replay) = mkx_record::Replay::open(&path)
    {
        summary.meta.info = replay.info().clone();
    }
    Some(Entry {
        duplicates: Vec::new(),
        aliases: Vec::new(),
        game_len: summary.game_len,
        recording: Recording::Available(path),
        match_id: None,
        origin: MatchOrigin::File,
        hill_side: None,
        meta: summary.meta,
        match_data: summary.match_data,
    })
}

fn unique(entries: Vec<(Entry, Option<[u8; 32]>)>) -> Vec<Entry> {
    let mut seen = std::collections::HashMap::<[u8; 32], usize>::new();
    let mut result: Vec<Entry> = Vec::new();
    for (entry, digest) in entries {
        if let Some(key) = digest {
            if let Some(&i) = seen.get(&key) {
                let first = &mut result[i];
                if let Recording::Available(path) = entry.recording {
                    first.duplicates.push(path);
                }
                first.meta.favorite |= entry.meta.favorite;
                first.meta.fill_missing(&entry.meta);
                for (primary, copy) in first.meta.players.iter().zip(&entry.meta.players) {
                    if primary.steam_id == copy.steam_id
                        && primary.name != copy.name
                        && let (Some(id), Some(name)) = (&copy.steam_id, &copy.name)
                    {
                        first.aliases.push((id.clone(), name.clone()));
                    }
                }
                if let Some(data) = entry.match_data {
                    match &mut first.match_data {
                        Some(existing) => existing.fill_missing(&data),
                        None => first.match_data = Some(data),
                    }
                }
                continue;
            }
            seen.insert(key, result.len());
        }
        result.push(entry);
    }
    result
}

fn game_hash(path: &Path) -> Option<[u8; 32]> {
    let raw = mkx_record::Replay::read_bytes(path).ok()?;
    Some(publish::hash(&Mkxr::from_bytes(&raw).ok()?.game))
}

/// All readable `.mkxr` in `dir`, newest first. Unreadable files are skipped.
pub fn scan(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
        })
        .filter_map(read_entry)
        .collect();
    out.sort_by(|a, b| {
        b.meta
            .saved_unix
            .cmp(&a.meta.saved_unix)
            .then_with(|| a.path().cmp(&b.path()))
    });
    let mut sizes = std::collections::HashMap::new();
    for entry in &out {
        *sizes.entry(entry.game_len).or_insert(0usize) += 1;
    }
    unique(
        out.into_iter()
            .map(|item| {
                let digest = if sizes[&item.game_len] > 1 {
                    item.path().and_then(game_hash)
                } else {
                    None
                };
                (item, digest)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    /// Real archive: `MKX_ARCHIVE_DIR=<folder with .mkxr> cargo test`.
    #[test]
    fn real_archive() {
        let Ok(dir) = std::env::var("MKX_ARCHIVE_DIR") else {
            return;
        };
        let list = super::scan(std::path::Path::new(&dir));
        assert!(!list.is_empty());
        assert!(
            list.windows(2)
                .all(|w| w[0].meta.saved_unix >= w[1].meta.saved_unix)
        );
    }
}
