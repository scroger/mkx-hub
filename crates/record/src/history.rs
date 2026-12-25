//! A local observation is separate from the transferable MKXR container.
use crate::{Meta, match_data::MatchData};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchKey {
    pub session: [u8; 16],
    pub start: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub sha256: [u8; 32],
    pub len: u32,
}

/// No recording payload, filesystem path or account of the viewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub key: MatchKey,
    /// Account observed throughout this match, independent of the current UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<SteamId>,
    pub meta: Meta,
    pub mtch: Vec<u8>,
    pub fingerprint: Option<Fingerprint>,
}

impl Observation {
    pub fn checked_data(&self) -> Option<MatchData> {
        let m = &self.meta;
        let info = &m.info;
        let data = MatchData::parse(&self.mtch).ok()?;
        let valid_label = |text: &str| text.len() <= 512 && !text.contains('\0');
        (self.key.start > 0
            && self.key.session != [0; 16]
            && m.schema == crate::mkxr::META_SCHEMA
            && m.saved_unix > 0
            && !m.favorite
            && m.recorder.is_none()
            && m.source
                .strip_prefix("RecentRecording")
                .is_some_and(|s| matches!(s.as_bytes(), [b'0'..=b'9']))
            && valid_label(&m.writer)
            && valid_label(&info.arena)
            && valid_label(&info.version)
            && info.fighters.len() <= 2
            && info.variations.len() <= 2
            && info
                .fighters
                .iter()
                .chain(&info.variations)
                .all(|s| valid_label(s))
            && m.players.iter().all(|p| {
                p.name.as_deref().is_none_or(valid_label)
                    && p.steam_id
                        .as_deref()
                        .is_none_or(|id| id.len() <= 20 && id.parse::<u64>().is_ok())
            })
            && self.fingerprint.as_ref().is_none_or(|f| {
                f.len as usize > crate::save::HEADER_LEN && f.len as usize <= crate::MAX_FILE_SIZE
            })
            && data.supported_match()
            && data.bytes()[2] == 1
            && data.bytes()[6] <= 1)
            .then_some(data)
    }
}

/// Only accepted on the local event channel. Never put this in replay metadata.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u64")]
pub struct SteamId(u64);

impl std::fmt::Debug for SteamId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SteamId(<local>)")
    }
}

impl TryFrom<u64> for SteamId {
    type Error = &'static str;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        (value >> 32 == 0x0110_0001 && value as u32 != 0)
            .then_some(Self(value))
            .ok_or("invalid local account")
    }
}

impl SteamId {
    pub fn get(self) -> u64 {
        self.0
    }

    pub fn side(self, players: &[crate::Player; 2]) -> Option<usize> {
        match players
            .each_ref()
            .map(|p| p.steam_id.as_deref().and_then(|s| s.parse::<u64>().ok()) == Some(self.0))
        {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameProfile {
    pub id: SteamId,
    pub name: Option<String>,
}

impl std::fmt::Debug for GameProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GameProfile(<local>)")
    }
}

impl GameProfile {
    pub fn valid(&self) -> bool {
        self.name
            .as_ref()
            .is_none_or(|s| !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0'))
    }
}
