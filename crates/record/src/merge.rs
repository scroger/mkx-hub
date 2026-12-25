//! Fill missing fields without re-encoding unrelated chunks of the destination.
use crate::match_data::MatchData;
use crate::mkxr::{MkxrError, push_chunk};
use crate::{Meta, Mkxr, Player};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

impl Player {
    pub fn fill_missing(&mut self, other: &Self) {
        let known = |s: &Option<String>| s.as_ref().is_some_and(|s| !s.is_empty());
        if known(&self.steam_id) && known(&other.steam_id) && self.steam_id != other.steam_id {
            return;
        }
        if !known(&self.steam_id) && known(&other.steam_id) {
            if known(&self.name) && known(&other.name) && self.name != other.name {
                return;
            }
            self.steam_id.clone_from(&other.steam_id);
        }
        if !known(&self.name) && known(&other.name) {
            self.name.clone_from(&other.name);
        }
    }
}

impl Meta {
    pub fn fill_missing(&mut self, other: &Self) {
        for (player, incoming) in self.players.iter_mut().zip(&other.players) {
            player.fill_missing(incoming);
        }
        if self.saved_unix == 0 && other.saved_unix > 0 {
            self.saved_unix = other.saved_unix;
        }
    }
}

impl MatchData {
    /// Preserve existing evidence and unknown revisions. Mode and outcome
    /// have independent sources and can be supplied by different copies.
    pub fn fill_missing(&mut self, other: &Self) {
        self.merge(other, false);
    }

    /// Update rounds and score after a confirmed replay. An imported copy
    /// does not establish a different mode or network type for a known match.
    pub fn with_playback_result(&self, incoming: &Self) -> Result<Self, MkxrError> {
        if self.bytes()[0] != 1
            || !incoming.from_playback()
            || (incoming.quitality_winner().is_none()
                && (self.quitality_winner().is_some() || incoming.result().is_none()))
        {
            return Ok(self.clone());
        }
        let mut context = self.clone();
        context.fill_missing(incoming);
        if incoming.quitality_winner().is_some()
            && (context.online() != Some(true) || !context.supported_match())
        {
            return Ok(self.clone());
        }
        Self::with_context(context.bytes(), context.bytes()[1], incoming.bytes())
    }

    fn merge(&mut self, other: &Self, local_capture: bool) {
        let (a, b) = (self.bytes(), other.bytes());
        if a[0] != 1
            || b[0] != 1
            || (a[1] != 0 && b[1] != 0 && a[1] != b[1])
            || (a[2] != 0 && b[2] != 0 && self.mode() != other.mode())
        {
            return;
        }
        let mode = if a[2] == 0 { b } else { a };
        // Source bytes in an imported file are not proof of local capture.
        let prefer_live =
            local_capture && self.from_playback() && b[6] == 1 && other.outcome() != 0;
        let result = if a[6] == 0 || prefer_live { b } else { a };
        if let Ok(merged) = Self::with_context(mode, a[1].max(b[1]), result) {
            *self = merged;
        }
    }

    fn with_context(mode: &[u8], network: u8, result: &[u8]) -> Result<Self, MkxrError> {
        let mut bytes = result[..12].to_vec();
        bytes[1] = network;
        bytes[2..4].copy_from_slice(&mode[2..4]);
        bytes.extend_from_slice(&mode[12..12 + usize::from(mode[3])]);
        bytes.extend_from_slice(&result[12 + usize::from(result[3])..]);
        Self::parse(&bytes)
    }
}

type Object = BTreeMap<String, Box<RawValue>>;

fn patch_meta(data: &[u8], old: &Meta, merged: &Meta) -> serde_json::Result<Vec<u8>> {
    // Raw values preserve unknown fields, including integers wider than u64.
    let mut object: Object = serde_json::from_slice(data)?;
    if old.favorite != merged.favorite {
        if merged.favorite {
            object.insert("favorite".into(), serde_json::value::to_raw_value(&true)?);
        } else {
            object.remove("favorite");
        }
    }
    if old.saved_unix != merged.saved_unix {
        object.insert(
            "saved_unix".into(),
            serde_json::value::to_raw_value(&merged.saved_unix)?,
        );
    }
    if old.players != merged.players {
        let mut players: [Object; 2] = serde_json::from_str(object["players"].get())?;
        for (i, player) in players.iter_mut().enumerate() {
            let (a, b) = (&old.players[i], &merged.players[i]);
            for (key, before, after) in [
                ("name", &a.name, &b.name),
                ("steam_id", &a.steam_id, &b.steam_id),
            ] {
                if before != after {
                    player.insert(key.into(), serde_json::value::to_raw_value(after)?);
                }
            }
        }
        object.insert("players".into(), serde_json::value::to_raw_value(&players)?);
    }
    serde_json::to_vec(&object)
}

impl Mkxr {
    /// Change only the favorite flag. Validation establishes all chunk boundaries.
    pub fn with_favorite(original: &[u8], favorite: bool) -> Result<Vec<u8>, MkxrError> {
        let old = Self::from_bytes(original)?;
        let mut offset = usize::from(u16::from_le_bytes([original[8], original[9]]));
        let mut out = original[..offset].to_vec();
        while offset < original.len() {
            let start = offset + 8;
            let len = u32::from_le_bytes(original[offset + 4..start].try_into().unwrap()) as usize;
            let end = start + len + 4;
            match &original[offset..offset + 4] {
                b"META" if favorite != old.meta.favorite => {
                    let mut meta = old.meta.clone();
                    meta.favorite = favorite;
                    let json = patch_meta(&original[start..start + len], &old.meta, &meta)
                        .map_err(|e| MkxrError::BadMeta(e.to_string()))?;
                    push_chunk(&mut out, b"META", &json);
                }
                _ => out.extend_from_slice(&original[offset..end]),
            }
            offset = end;
        }
        if out.len() > crate::MAX_FILE_SIZE {
            return Err(MkxrError::TooLarge);
        }
        Self::from_bytes(&out)?;
        Ok(out)
    }

    /// Returns None for an unchanged recording. Never replace a known outcome. Only edit a validated archive container.
    pub fn enriched(original: &[u8], incoming: &Self) -> Result<Option<Vec<u8>>, MkxrError> {
        Self::merge_copy(original, incoming, false)
    }

    /// Only for a locally captured match. Manual imports must use enriched.
    pub fn with_local_capture(
        original: &[u8],
        incoming: &Self,
    ) -> Result<Option<Vec<u8>>, MkxrError> {
        Self::merge_copy(original, incoming, true)
    }

    fn merge_copy(
        original: &[u8],
        incoming: &Self,
        local_capture: bool,
    ) -> Result<Option<Vec<u8>>, MkxrError> {
        let old = Self::from_bytes(original)?;
        if old.game != incoming.game {
            return Err(MkxrError::BadMatch);
        }
        let mut meta = old.meta.clone();
        meta.fill_missing(&incoming.meta);
        let mut data = old.match_data.clone();
        if let Some(other) = &incoming.match_data {
            match &mut data {
                Some(existing) => existing.merge(other, local_capture),
                None => data = Some(other.clone()),
            }
        }
        if meta == old.meta && data == old.match_data {
            return Ok(None);
        }
        Self::rewrite(original, old, meta, data)
    }

    pub fn with_playback_score(
        original: &[u8],
        rounds: crate::match_data::LiveRounds,
    ) -> Result<Option<Vec<u8>>, MkxrError> {
        let old = Self::from_bytes(original)?;
        let Some(data) = rounds.playback(old.match_data.as_ref()) else {
            return Ok(None);
        };
        let meta = old.meta.clone();
        Self::rewrite(original, old, meta, Some(data))
    }

    fn rewrite(
        original: &[u8],
        old: Self,
        meta: Meta,
        data: Option<MatchData>,
    ) -> Result<Option<Vec<u8>>, MkxrError> {
        // The metadata prefix was checked by from_bytes; require the standard
        // ordering before changing it. Copy the extended header and tail verbatim.
        let start = usize::from(u16::from_le_bytes([original[8], original[9]]));
        let chunk_end = |offset: usize| -> Result<usize, MkxrError> {
            let n = original
                .get(offset + 4..offset + 8)
                .ok_or(MkxrError::Truncated)?;
            let end = offset + 12 + u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
            if end > original.len() {
                return Err(MkxrError::Truncated);
            }
            Ok(end)
        };
        if original.get(start..start + 4) != Some(b"META") {
            return Err(MkxrError::MissingChunk("META"));
        }
        let end = chunk_end(start)?;
        let mut out = original[..start].to_vec();
        if old.meta != meta {
            let json = patch_meta(&original[start + 8..end - 4], &old.meta, &meta)
                .map_err(|e| MkxrError::BadMeta(e.to_string()))?;
            push_chunk(&mut out, b"META", &json);
        } else {
            out.extend_from_slice(&original[start..end]);
        }
        let mut tail = end;
        if old.match_data != data {
            if old.match_data.is_some() {
                if original.get(end..end + 4) != Some(b"mtch") {
                    return Err(MkxrError::BadMatch);
                }
                tail = chunk_end(end)?;
            }
            if let Some(data) = data {
                push_chunk(&mut out, b"mtch", data.bytes());
            }
        }
        out.extend_from_slice(&original[tail..]);
        if out.len() > crate::MAX_FILE_SIZE {
            return Err(MkxrError::TooLarge);
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Mkxr {
        Mkxr::from_bytes(include_bytes!("../testdata/v1.0-result.mkxr")).unwrap()
    }

    #[test]
    fn favorite_edits_preserve_future_chunks() {
        let mut file = sample();
        file.match_data = Some(MatchData::parse(&[99, 4, 5, 6]).unwrap());
        let mut raw = file.to_bytes();
        push_chunk(&mut raw, b"more", b"future");
        let marked = Mkxr::with_favorite(&raw, true).unwrap();
        let parsed = Mkxr::from_bytes(&marked).unwrap();
        assert_eq!(parsed.game, file.game);
        assert_eq!(parsed.match_data, file.match_data);
        assert!(parsed.meta.favorite);
        assert_eq!(Mkxr::with_favorite(&marked, true).unwrap(), marked);
        let cleared = Mkxr::with_favorite(&marked, false).unwrap();
        let mut expected = file.to_bytes();
        push_chunk(&mut expected, b"more", b"future");
        let tail =
            |bytes: &[u8]| 22 + u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize;
        assert_eq!(&cleared[tail(&cleared)..], &expected[tail(&expected)..]);
        assert_eq!(Mkxr::from_bytes(&cleared).unwrap(), file);
    }

    #[test]
    fn keeps_unknown_data_and_header() {
        let incoming = sample();
        let mut original = incoming.clone();
        original.match_data = None;
        original.meta.players[0].name = None;
        let bytes = original.to_bytes();
        let mut out = bytes[..10].to_vec();
        out[8..10].copy_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&[42, 55]);
        let json = serde_json::to_string(&original.meta)
            .unwrap()
            .replacen('{', r#"{"large":123456789012345678901234567890,"#, 1)
            .replace(r#""players":[{}"#, r#""players":[{"custom":true}"#);
        push_chunk(&mut out, b"META", json.as_bytes());
        let tail = out.len();
        push_chunk(&mut out, b"more", b"extension");
        push_chunk(&mut out, b"GAME", &original.game);
        push_chunk(&mut out, b"extn", b"local");
        push_chunk(&mut out, b"last", b"bytes");
        let marked = Mkxr::with_favorite(&out, true).unwrap();
        assert!(marked.ends_with(&out[tail..]));
        assert!(String::from_utf8_lossy(&marked).contains("123456789012345678901234567890"));
        let merged = Mkxr::enriched(&out, &incoming).unwrap().unwrap();
        assert_eq!(&merged[..12], &out[..12]);
        assert!(merged.ends_with(&out[tail..]));
        let text = String::from_utf8_lossy(&merged);
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""custom":true"#));
        let parsed = Mkxr::from_bytes(&merged).unwrap();
        assert_eq!(parsed.meta.players, incoming.meta.players);
        assert_eq!(parsed.match_data, incoming.match_data);
        assert!(Mkxr::enriched(&merged, &incoming).unwrap().is_none());
    }

    #[test]
    fn refuses_different_game_and_preserves_known_identity() {
        let mut old = sample();
        let mut incoming = old.clone();
        old.meta.players[0].steam_id = Some("1".into());
        old.meta.players[0].name = None;
        incoming.meta.players[0].steam_id = Some("2".into());
        old.match_data = Some(MatchData::parse(&[2, 99]).unwrap());
        assert!(
            Mkxr::enriched(&old.to_bytes(), &incoming)
                .unwrap()
                .is_none()
        );
        incoming.game.push(0);
        assert!(Mkxr::enriched(&old.to_bytes(), &incoming).is_err());
    }

    #[test]
    fn mode_and_score_have_independent_sources() {
        let full = sample().match_data.unwrap();
        let mut partial = full.bytes().to_vec();
        partial[4..10].copy_from_slice(&[0, 0, 0, 0, 255, 255]);
        partial.truncate(12 + usize::from(partial[3]));
        let mut mode = MatchData::parse(&partial).unwrap();
        let mut result = full.bytes().to_vec();
        result.drain(12..12 + usize::from(result[3]));
        result[2..4].fill(0);
        let mut result = MatchData::parse(&result).unwrap();
        result.fill_missing(&mode);
        assert_eq!(result, full);
        mode.fill_missing(&result);
        assert_eq!(mode, full);
    }
}
