//! Optional MKXR 1.0 "mtch" block. All fields are bytes, no native padding.
//! Revision, network, mode source, mode length, outcome, end, result source,
//! round count, P1/P2 score, two reserved bytes, mode, (outcome, reason)*.
use crate::mkxr::MkxrError;

#[cfg(test)]
const PRIVATE: &str = "GM_PRIVATE_MATCH_ON_1V1";
const HEADER: usize = 12;
const UNKNOWN: u8 = 255;
const QUITALITY: u8 = 4;
pub const KOTH: &str = "GM_PLAYER_MATCH_ON_KOTH";
pub const PRIVATE_KOTH: &str = "GM_PRIVATE_MATCH_ON_KOTH";

pub const SURVIVOR: &str = "GM_PLAYER_MATCH_ON_SURVIVOR";
pub const PRIVATE_SURVIVOR: &str = "GM_PRIVATE_MATCH_ON_SURVIVOR";

pub fn is_survivor(mode: Option<&str>) -> bool {
    matches!(mode, Some(SURVIVOR | PRIVATE_SURVIVOR))
}

pub fn is_room(mode: Option<&str>) -> bool {
    is_hill(mode) || is_survivor(mode)
}

pub fn is_hill(mode: Option<&str>) -> bool {
    matches!(mode, Some(KOTH | PRIVATE_KOTH))
}

pub const MAX_V1_LEN: usize = HEADER + 31 + 2 * u8::MAX as usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchData(Vec<u8>);

/// Offline labels are presentation only. The two slots can share a Steam account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalMatch {
    SingleVersus,
    Other,
}

fn valid_mode(code: &[u8]) -> bool {
    code.len() <= 31
        && code
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

fn supported(online: Option<bool>, mode: &str) -> bool {
    matches!(
        (online, mode),
        (
            Some(true),
            "GM_PRIVATE_MATCH_ON_1V1"
                | "GM_PLAYER_MATCH_ON_1V1"
                | KOTH
                | PRIVATE_KOTH
                | SURVIVOR
                | PRIVATE_SURVIVOR
        ) | (Some(false), "GM_MULTI_VERSUS_OFF" | "GM_SINGLE_VERSUS_OFF")
    )
}

impl MatchData {
    pub fn supported_match(&self) -> bool {
        supported(self.online(), self.mode().unwrap_or_default())
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn parse(b: &[u8]) -> Result<Self, MkxrError> {
        if b.is_empty() {
            return Err(MkxrError::BadMatch);
        }
        if b[0] != 1 {
            return Ok(Self(b.to_vec()));
        }
        if !(HEADER..=MAX_V1_LEN).contains(&b.len()) {
            return Err(MkxrError::BadMatch);
        }
        let split = HEADER + usize::from(b[3]);
        if b.len() != split + 2 * usize::from(b[7])
            || !valid_mode(&b[HEADER..split])
            || b[1] > 2
            || b[2] > 3
            || (b[2] == 0) != (b[3] == 0)
            || b[4] > 4
            || b[5] > QUITALITY
            || b[6] > 2
            || (b[8] == UNKNOWN) != (b[9] == UNKNOWN)
            || (b[6] == 0 && (b[4] != 0 || b[5] != 0 || b[7] != 0 || b[8] != UNKNOWN))
            || (matches!(b[5], 2 | 3) && b[4] != 4)
            || (b[4] == 4 && b[5] == 1)
            || (b[8] != UNKNOWN && ((b[4] == 1 && b[8] <= b[9]) || (b[4] == 2 && b[8] >= b[9])))
            || b[10..12] != [0, 0]
            || b[split..]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|r| r[0] > 3 || r[1] > 2)
        {
            return Err(MkxrError::BadMatch);
        }
        // Quitality awards the match to one side without a round score.
        if b[5] == QUITALITY
            && (b[1] != 2
                || !matches!(b[4], 1 | 2)
                || b[7] != 0
                || b[8] != UNKNOWN
                || !supported(
                    Some(true),
                    std::str::from_utf8(&b[HEADER..split]).unwrap_or(""),
                ))
        {
            return Err(MkxrError::BadMatch);
        }
        // Round details are optional. Never infer how a draw or an unknown
        // round was scored, but a confirmed win cannot disappear from the score.
        if b[7] != 0 && b[8] != UNKNOWN {
            let mut wins = [0u8; 2];
            for pair in b[split..].as_chunks::<2>().0 {
                if matches!(pair[0], 1 | 2) {
                    wins[usize::from(pair[0] - 1)] += 1;
                }
            }
            if wins[0] > b[8] || wins[1] > b[9] || (wins[0] + wins[1] == b[7] && wins != b[8..10]) {
                return Err(MkxrError::BadMatch);
            }
        }
        Ok(Self(b.to_vec()))
    }

    pub fn mode(&self) -> Option<&str> {
        let b = &self.0;
        if b[0] != 1 || b[3] == 0 {
            return None;
        }
        std::str::from_utf8(&b[HEADER..HEADER + usize::from(b[3])]).ok()
    }

    /// Connection type is independent of the exact game mode.
    pub fn online(&self) -> Option<bool> {
        match self.0.as_slice() {
            [1, 1, ..] => Some(false),
            [1, 2, ..] => Some(true),
            _ => None,
        }
    }

    /// An absent Steam ID or nickname is not evidence of a CPU opponent.
    pub fn local_match(&self) -> Option<LocalMatch> {
        match (self.online(), self.mode()) {
            (Some(true), _) => None,
            (_, Some("GM_SINGLE_VERSUS_OFF")) => Some(LocalMatch::SingleVersus),
            (Some(false), _) | (_, Some("GM_MULTI_VERSUS_OFF")) => Some(LocalMatch::Other),
            _ => None,
        }
    }

    pub fn from_playback(&self) -> bool {
        self.0[0] == 1 && self.0[6] == 2
    }

    /// Confirmed outcome in slot order, even when no round scores are available.
    pub fn outcome(&self) -> u8 {
        let b = &self.0;
        if b[0] == 1 && b[6] != 0 { b[4] } else { 0 }
    }

    /// Winner in slot order when MKX explicitly reported a Quitality.
    pub fn quitality_winner(&self) -> Option<u8> {
        let b = &self.0;
        (b[0] == 1 && b[5] == QUITALITY).then(|| b[4])
    }

    /// Winner (1 or 2), followed by the score in slot order.
    pub fn result(&self) -> Option<(u8, [u8; 2])> {
        let b = &self.0;
        (b[0] == 1 && matches!(b[4], 1 | 2) && b[8] != UNKNOWN).then(|| (b[4], [b[8], b[9]]))
    }
}

/// Evidence for a single recording. Never infer the winner from a save event.
#[derive(Debug, Default)]
pub struct LiveRounds {
    sides: Vec<u8>,
    final_score: Option<[u8; 2]>,
    quitality_winner: Option<u8>,
    uncertain: bool,
}

impl LiveRounds {
    pub fn invalidate(&mut self) {
        self.uncertain = true;
    }

    /// Accept only the observed first-to-two rules for ordinary finishes.
    pub fn observe(&mut self, number: i32, side: u8, wins: [i32; 2], finished: bool) {
        self.round(number, side, wins, finished, false);
    }

    /// Call only for a final snapshot with independent evidence of Quitality.
    pub fn observe_quitality(&mut self, number: i32, side: u8, wins: [i32; 2]) {
        self.round(number, side, wins, true, true);
    }

    fn round(&mut self, number: i32, side: u8, wins: [i32; 2], finished: bool, quitality: bool) {
        if self.uncertain {
            return;
        }
        let n = self.sides.len();
        if !matches!(side, 1 | 2) || !(1..=3).contains(&number) {
            self.invalidate();
            return;
        }
        let round = number as usize;
        if round <= n {
            if self.sides[round - 1] != side
                || finished != (round == n && self.final_score.is_some())
            {
                self.invalidate();
                return;
            }
        } else if round == n + 1 && self.final_score.is_none() {
            self.sides.push(side);
        } else {
            self.invalidate();
            return;
        }
        // Rollback can repeat an earlier round after a later one. Validate
        // against the historical score, without rolling the live score back.
        let p1 = self.sides[..round].iter().filter(|&&w| w == 1).count() as u8;
        let score = [p1, round as u8 - p1];
        if score.map(i32::from) != wins || (!finished && score.contains(&2)) {
            self.invalidate();
        } else if finished {
            self.final_score = Some(score);
            // A repeated snapshot may outlive the game's Quitality indicator.
            if quitality {
                self.quitality_winner = Some(side);
            }
        }
    }

    fn confirmed(&self, single: bool) -> Option<[u8; 2]> {
        self.final_score.filter(|score| {
            !self.uncertain
                && (self.quitality_winner.is_some()
                    || score.contains(&2)
                    || (single && self.sides.len() == 1))
        })
    }

    pub fn finish(self, online: Option<bool>, mode: Option<&str>) -> Option<MatchData> {
        let mode = mode
            .filter(|s| valid_mode(s.as_bytes()) && *s != "GM_MATCH_REPLAY")
            .unwrap_or("");
        let network = match online {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        if network == 0 && mode.is_empty() {
            return None;
        }
        let mut b = vec![
            1,
            network,
            u8::from(!mode.is_empty()),
            mode.len() as u8,
            0,
            0,
            0,
            0,
            UNKNOWN,
            UNKNOWN,
            0,
            0,
        ];
        b.extend_from_slice(mode.as_bytes());
        if supported(online, mode) {
            self.append_result(&mut b, 1, is_survivor(Some(mode)));
        }
        Some(MatchData(b))
    }

    fn append_result(self, b: &mut Vec<u8>, source: u8, single: bool) {
        if let Some([a, c]) = self.confirmed(single) {
            if let Some(winner) = self.quitality_winner {
                if b[1] == 2 {
                    b[4..10].copy_from_slice(&[winner, QUITALITY, source, 0, UNKNOWN, UNKNOWN]);
                }
                return;
            }
            // The round flags establish a winner, not the method of victory.
            b[4..10].copy_from_slice(&[
                if a > c { 1 } else { 2 },
                0,
                source,
                self.sides.len() as u8,
                a,
                c,
            ]);
            for side in self.sides {
                b.extend_from_slice(&[side, 0]);
            }
        }
    }

    pub(crate) fn playback(self, previous: Option<&MatchData>) -> Option<MatchData> {
        let single = previous.is_some_and(|p| p.online() == Some(true) && is_survivor(p.mode()));
        let score = self.confirmed(single)?;
        if self.quitality_winner.is_some() {
            let p = previous?;
            if p.online() != Some(true)
                || !p.supported_match()
                || p.quitality_winner() == self.quitality_winner
            {
                return None;
            }
        } else if previous
            .is_some_and(|p| p.0[0] != 1 || p.quitality_winner().is_some() || p.0[8..10] == score)
        {
            return None;
        }
        let mut bytes = match previous {
            Some(data) => data.0[..HEADER + usize::from(data.0[3])].to_vec(),
            None => vec![0; HEADER],
        };
        bytes[0] = 1;
        self.append_result(&mut bytes, 2, single);
        Some(MatchData(bytes))
    }
}

/// Evidence for one uninterrupted attempt. A menu transition alone is not a finish.
#[derive(Debug, Default)]
pub struct PlaybackRounds {
    rounds: LiveRounds,
    tick: u32,
    final_tick: Option<u32>,
    loading: bool,
}

impl PlaybackRounds {
    pub fn tick(&mut self, tick: u32) {
        // The engine also emits a zero-based loading clock. The recorded
        // fight starts at 1 on a separate clock, before the first round ends.
        if tick == 0 && self.tick == 0 && !self.loading {
            self.loading = true;
            return;
        }
        if self.loading && tick == 1 && self.tick > 1 {
            self.loading = false;
            self.tick = 0;
        }
        if self.tick.checked_add(1) != Some(tick) {
            self.invalidate();
        }
        self.tick = tick;
    }
    pub fn invalidate(&mut self) {
        self.rounds.invalidate();
    }
    pub fn observe(&mut self, number: i32, side: u8, wins: [i32; 2], finished: bool) {
        self.rounds.observe(number, side, wins, finished);
        self.check_round(finished);
    }
    pub fn observe_quitality(&mut self, number: i32, side: u8, wins: [i32; 2]) {
        self.rounds.observe_quitality(number, side, wins);
        self.check_round(true);
    }
    fn check_round(&mut self, finished: bool) {
        if self.loading || self.tick == 0 {
            self.invalidate();
        }
        // The original mode is available only when updating the matching file.
        // Retain a completed single round here and require Survivor at that point.
        if finished && self.rounds.confirmed(true).is_some() {
            self.final_tick.get_or_insert(self.tick);
        }
    }
    pub fn progress(&self) -> u32 {
        self.tick
    }
    pub fn finish(self, frames: u32) -> Option<LiveRounds> {
        // The recording includes a variable post-match tail. Require the game's
        // final round and continued playback after it, within the recorded stream.
        (self.final_tick.is_some_and(|t| t < self.tick)
            && self.tick <= frames
            && self.rounds.confirmed(true).is_some())
        .then_some(self.rounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitality_awards_one_match_without_exposing_a_round_score() {
        for sides in [
            &[1][..],
            &[2],
            &[1, 2],
            &[2, 1],
            &[1, 1],
            &[2, 2],
            &[1, 2, 1],
            &[2, 1, 2],
        ] {
            let mut r = LiveRounds::default();
            let mut wins = [0, 0];
            for (i, &side) in sides.iter().enumerate() {
                wins[usize::from(side - 1)] += 1;
                let n = i as i32 + 1;
                if i + 1 == sides.len() {
                    // The marker can appear or disappear between duplicate final callbacks.
                    r.observe(n, side, wins, true);
                    r.observe_quitality(n, side, wins);
                    r.observe_quitality(n, side, wins);
                    r.observe(n, side, wins, true);
                } else {
                    r.observe(n, side, wins, false);
                }
            }
            if sides.len() > 1 {
                let side = sides[0];
                r.observe(1, side, if side == 1 { [1, 0] } else { [0, 1] }, false);
            }
            let m = r.finish(Some(true), Some(PRIVATE)).unwrap();
            let winner = *sides.last().unwrap();
            assert_eq!(m.outcome(), winner);
            assert_eq!(m.quitality_winner(), Some(winner));
            assert_eq!(m.result(), None);
            assert_eq!(&m.bytes()[4..10], &[winner, 4, 1, 0, 255, 255]);
            assert_eq!(m.bytes().len(), HEADER + PRIVATE.len());
            assert_eq!(MatchData::parse(m.bytes()).unwrap(), m);
        }
    }

    #[test]
    fn ambiguous_finishes_do_not_grant_quitality() {
        for i in 0..10 {
            let mut r = LiveRounds::default();
            if i == 0 {
                r.observe(1, 1, [1, 0], true);
            } else {
                r.observe_quitality(1, 1, [1, 0]);
                match i {
                    1 => r.observe_quitality(1, 2, [0, 1]),
                    2 => r.observe_quitality(1, 1, [0, 1]),
                    3 => r.observe(1, 1, [1, 0], false),
                    4 => r.observe(2, 1, [2, 0], true),
                    5 => r.invalidate(),
                    6 => r.observe_quitality(1, 0, [1, 0]),
                    7 => r.observe_quitality(3, 1, [2, 1]),
                    _ => {}
                }
            }
            let mode = match i {
                8 => "GM_SINGLE_VERSUS_OFF",
                9 => "GM_UNKNOWN",
                _ => PRIVATE,
            };
            let m = r.finish(Some(i != 8), Some(mode)).unwrap();
            assert_eq!(m.outcome(), 0, "{i}");
            assert_eq!(m.quitality_winner(), None);
            assert_eq!(MatchData::parse(m.bytes()).unwrap(), m);
        }
    }

    #[test]
    fn reject_invalid_quitality_context_and_round_details() {
        let mut r = LiveRounds::default();
        r.observe_quitality(1, 2, [0, 1]);
        let m = r.finish(Some(true), Some(PRIVATE)).unwrap();
        for (i, v) in [
            (1, 0),
            (1, 1),
            (4, 0),
            (4, 3),
            (4, 4),
            (5, 5),
            (6, 0),
            (HEADER, b'X'),
        ] {
            let mut b = m.bytes().to_vec();
            b[i] = v;
            assert_eq!(MatchData::parse(&b), Err(MkxrError::BadMatch), "{i}");
        }
        let mut b = m.bytes().to_vec();
        b[8..10].copy_from_slice(&[0, 1]);
        assert!(MatchData::parse(&b).is_err());
        let mut b = m.bytes().to_vec();
        b[7] = 1;
        b.extend_from_slice(&[2, 0]);
        assert!(MatchData::parse(&b).is_err());
        assert_eq!(MatchData::parse(&[2]).unwrap().quitality_winner(), None);
    }

    #[test]
    fn quitality_playback_requires_a_complete_online_attempt() {
        let before = LiveRounds::default()
            .finish(Some(true), Some(PRIVATE))
            .unwrap();
        let attempt = || {
            let mut r = PlaybackRounds::default();
            r.tick(1);
            r.observe_quitality(1, 2, [0, 1]);
            r
        };
        assert!(attempt().finish(2).is_none());
        let mut gap = attempt();
        gap.tick(3);
        assert!(gap.finish(3).is_none());
        let complete = || {
            let mut r = attempt();
            r.tick(2);
            r.finish(2).unwrap()
        };
        let local = LiveRounds::default().finish(Some(false), Some("GM_MULTI_VERSUS_OFF"));
        assert!(complete().playback(None).is_none());
        assert!(complete().playback(local.as_ref()).is_none());
        let after = complete().playback(Some(&before)).unwrap();
        assert!(after.from_playback());
        assert_eq!(after.quitality_winner(), Some(2));
        assert_eq!(after.result(), None);
        assert_eq!(MatchData::parse(after.bytes()).unwrap(), after);
        assert!(complete().playback(Some(&after)).is_none());
        let mut normal = LiveRounds::default();
        normal.observe(1, 1, [1, 0], false);
        normal.observe(2, 1, [2, 0], true);
        assert!(normal.playback(Some(&after)).is_none());
    }

    #[test]
    fn private_finals() {
        for sides in [
            &[1, 1][..],
            &[2, 2],
            &[1, 2, 1],
            &[2, 1, 1],
            &[2, 1, 2],
            &[1, 2, 2],
        ] {
            let mut r = LiveRounds::default();
            let mut wins = [0, 0];
            for (i, &w) in sides.iter().enumerate() {
                wins[w as usize - 1] += 1;
                for _ in 0..2 {
                    r.observe(i as i32 + 1, w, wins, i + 1 == sides.len());
                }
            }
            let m = r.finish(Some(true), Some(PRIVATE)).unwrap();
            assert_eq!(
                m.result(),
                Some((*sides.last().unwrap(), wins.map(|x| x as u8)))
            );
            assert_eq!(MatchData::parse(m.bytes()).unwrap(), m);
            assert_eq!(m.mode(), Some(PRIVATE));
            for n in 0..m.bytes().len() {
                assert!(MatchData::parse(&m.bytes()[..n]).is_err());
            }
        }
    }
    #[test]
    fn exact_limits_and_opaque_revisions() {
        let mut b = vec![1, 2, 3, 31, 1, 1, 1, 255, 254, 1, 0, 0];
        b.extend_from_slice(&[b'A'; 31]);
        for _ in 0..254 {
            b.extend_from_slice(&[1, 1]);
        }
        b.extend_from_slice(&[2, 2]);
        assert_eq!(b.len(), 553);
        assert_eq!(MatchData::parse(&b).unwrap().result(), Some((1, [254, 1])));
        b.push(0);
        assert_eq!(MatchData::parse(&b), Err(MkxrError::BadMatch));
        b[0] = 2;
        assert_eq!(MatchData::parse(&b).unwrap().bytes(), b);
        let mut mode = vec![1, 0, 1, 32, 0, 0, 0, 0, 255, 255, 0, 0];
        mode.extend_from_slice(&[b'A'; 32]);
        assert!(MatchData::parse(&mode).is_err());
    }

    #[test]
    fn reject_contradictory_evidence_without_guessing_draws() {
        let valid = [1, 2, 0, 0, 1, 1, 1, 2, 2, 0, 0, 0, 1, 1, 1, 2];
        for (index, value) in [
            (1, 3),
            (2, 1),
            (4, 2),
            (5, 2),
            (6, 0),
            (7, 3),
            (8, 255),
            (8, 3),
            (9, 1),
            (10, 1),
            (12, 2),
            (13, 3),
        ] {
            let mut invalid = valid;
            invalid[index] = value;
            assert_eq!(
                MatchData::parse(&invalid),
                Err(MkxrError::BadMatch),
                "{index}"
            );
        }
        for side in [0, 3] {
            let mut partial = valid;
            partial[12] = side;
            assert!(MatchData::parse(&partial).is_ok());
        }
    }

    #[test]
    fn earlier_round_repeats_must_match_the_whole_snapshot() {
        for (side, score, finished, expected) in [
            (1, [1, 0], false, Some((1, [2, 1]))),
            (2, [0, 1], false, None),
            (1, [1, 1], false, None),
            (1, [1, 0], true, None),
        ] {
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], false);
            r.observe(2, 2, [1, 1], false);
            r.observe(1, 1, [1, 0], false);
            r.observe(3, 1, [2, 1], true);
            r.observe(1, side, score, finished);
            let data = r.finish(Some(true), Some(PRIVATE)).unwrap();
            assert_eq!(data.result(), expected);
            assert_eq!(data.online(), Some(true));
            assert_eq!(data.mode(), Some(PRIVATE));
            if expected.is_some() {
                assert_eq!(&data.bytes()[HEADER + PRIVATE.len()..], &[1, 0, 2, 0, 1, 0]);
            }
        }
        assert_eq!(
            LiveRounds::default()
                .finish(Some(false), None)
                .unwrap()
                .online(),
            Some(false)
        );
        assert_eq!(MatchData::parse(&[2]).unwrap().online(), None);
        assert!(!MatchData::parse(&[2]).unwrap().from_playback());
    }

    #[test]
    fn only_single_player_versus_identifies_a_bot() {
        let single = Some("GM_SINGLE_VERSUS_OFF");
        let multi = Some("GM_MULTI_VERSUS_OFF");
        for (online, mode, expected) in [
            (None, single, Some(LocalMatch::SingleVersus)),
            (Some(false), single, Some(LocalMatch::SingleVersus)),
            (None, multi, Some(LocalMatch::Other)),
            (Some(false), None, Some(LocalMatch::Other)),
            (Some(true), single, None),
            (None, Some("GM_MATCH_REPLAY"), None),
            (None, Some("GM_VERSUS"), None),
        ] {
            let data = LiveRounds::default().finish(online, mode);
            assert_eq!(data.as_ref().and_then(MatchData::local_match), expected);
        }
        assert_eq!(MatchData::parse(&[2]).unwrap().local_match(), None);
    }

    #[test]
    fn only_a_complete_clean_attempt_counts() {
        for case in 0..8 {
            let mut r = PlaybackRounds::default();
            r.tick(1);
            r.observe(1, 2, [0, 1], false);
            if case != 1 {
                r.observe(2, 2, [0, 2], true);
            }
            if case != 7 {
                r.tick(if case == 2 { 3 } else { 2 });
            }
            if case == 3 {
                r.invalidate();
            }
            if case == 4 {
                r.tick(1);
                r.tick(2);
            }
            let result = r.finish(match case {
                5 => 55,
                6 => 1,
                _ => 2,
            });
            assert_eq!(result.is_some(), matches!(case, 0 | 5));
        }
    }

    #[test]
    fn loading_clock_resets_once_before_combat() {
        for (ticks, valid) in [
            (vec![0, 1, 2, 3, 1, 2], true),
            (vec![0, 1, 2, 3], false),
            (vec![0, 1, 2, 1, 2, 1, 2], false),
            (vec![0, 1, 3, 1, 2], false),
            (vec![1, 2, 1, 2], false),
        ] {
            let mut r = PlaybackRounds::default();
            for t in ticks {
                r.tick(t);
            }
            r.observe(1, 1, [1, 0], false);
            r.observe(2, 1, [2, 0], true);
            r.tick(3);
            assert_eq!(r.finish(4).is_some(), valid);
        }
    }

    #[test]
    fn survivor_requires_one_confirmed_final_and_a_known_online_mode() {
        for side in [1, 2] {
            let score = if side == 1 { [1, 0] } else { [0, 1] };
            for mode in [SURVIVOR, PRIVATE_SURVIVOR] {
                let mut live = LiveRounds::default();
                live.observe(1, side, score, true);
                let data = live.finish(Some(true), Some(mode)).unwrap();
                assert!(data.supported_match());
                assert_eq!(data.result(), Some((side, score.map(|n| n as u8))));
                let blank = LiveRounds::default()
                    .finish(Some(true), Some(mode))
                    .unwrap();
                assert!(blank.result().is_none());
                let mut play = PlaybackRounds::default();
                play.tick(1);
                play.observe(1, side, score, true);
                play.tick(2);
                let updated = play.finish(2).unwrap().playback(Some(&blank)).unwrap();
                assert_eq!(updated.result(), data.result());
            }
        }
        for (online, mode, last) in [
            (true, PRIVATE_KOTH, true),
            (true, PRIVATE, true),
            (true, PRIVATE_SURVIVOR, false),
            (false, PRIVATE_SURVIVOR, true),
        ] {
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], last);
            let original = r.finish(Some(online), Some(mode)).unwrap();
            assert_eq!(original.result(), None);
            let mut play = PlaybackRounds::default();
            play.tick(1);
            play.observe(1, 1, [1, 0], last);
            play.tick(2);
            assert!(
                play.finish(2)
                    .and_then(|r| r.playback(Some(&original)))
                    .is_none()
            );
        }
    }

    #[test]
    fn versus_modes_keep_verified_rounds() {
        for (online, mode) in [
            (true, "GM_PLAYER_MATCH_ON_1V1"),
            (true, "GM_PLAYER_MATCH_ON_KOTH"),
            (true, "GM_PRIVATE_MATCH_ON_KOTH"),
            (false, "GM_SINGLE_VERSUS_OFF"),
            (false, "GM_MULTI_VERSUS_OFF"),
        ] {
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], false);
            r.observe(2, 1, [2, 0], true);
            assert_eq!(
                r.finish(Some(online), Some(mode)).unwrap().result(),
                Some((1, [2, 0]))
            );
        }
    }

    #[test]
    fn no_guessing() {
        for case in 0..5 {
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], false);
            match case {
                0 => {}
                1 => r.observe(3, 1, [2, 0], true),
                2 => r.observe(2, 1, [1, 1], true),
                3 => {
                    r.observe(1, 2, [0, 1], false);
                    r.observe(2, 1, [2, 0], true);
                }
                _ => r.observe(2, 1, [2, 0], true),
            }
            let mode = if case == 4 { "GM_UNKNOWN" } else { PRIVATE };
            let m = r.finish(Some(true), Some(mode)).unwrap();
            assert_eq!(m.mode(), Some(mode));
            assert_eq!(m.result(), None);
        }
    }
}
