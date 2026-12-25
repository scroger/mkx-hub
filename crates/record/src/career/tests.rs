use super::*;

fn words(v: &mut Vec<u8>, fields: &[u32]) {
    v.extend(fields.iter().flat_map(|x| x.to_le_bytes()));
}
fn map(v: &mut Vec<u8>, id: u32, pairs: &[(&str, u32)]) {
    words(v, &[id, pairs.len() as u32]);
    for &(k, n) in pairs {
        words(v, &[k.len() as u32 + 1]);
        v.extend(k.as_bytes());
        v.push(0);
        words(v, &[n]);
    }
}
fn section(v: &mut Vec<u8>, code: &str, wins: u32) {
    words(
        v,
        &[3, 20, 4, 12, 5, 8, 6, 2, 8, 4, 7, 0, 9, 0, 11, 0, 12, 0],
    );
    for id in [19, 15, 20, 344, 21, 22] {
        words(v, &[id, 0]);
    }
    map(v, 23, &[(code, 9), ("ZZ", 1)]);
    map(v, 24, &[("CJ 1", 5)]);
    map(v, 25, &[]);
    words(v, &[13, 0, 29, 0, 37, 0]);
    map(v, 36, &[(code, wins)]);
}
fn example(wins: u32) -> Vec<u8> {
    let mut v = vec![42; 15];
    words(&mut v, &[1, 134, 49, 0]);
    section(&mut v, "CJ", wins);
    v.extend([77; 13]);
    for id in [54, 55, 56] {
        map(&mut v, id, &[]);
    }
    for (id, a, b) in [(57, 7, 4), (58, 2, 3), (59, 5, 1)] {
        map(
            &mut v,
            id,
            &[
                ("GM_PLAYER_MATCH_ON_1V1", a),
                ("GM_PLAYER_MATCH_ON", a),
                ("GM_RANKED_ON", b),
            ],
        );
    }
    words(&mut v, &[60, 0, 2, 106]);
    section(&mut v, "RP", 1);
    v
}

#[test]
fn parent_modes_and_offline_scalar_are_distinct_from_character_maps() {
    let c = Career::from_payload(&example(7)).unwrap();
    assert_eq!(c.totals.online, Totals { wins: 5, losses: 6 });
    assert_eq!(
        c.totals.offline,
        Totals {
            wins: 12,
            losses: 8
        }
    );
    assert_eq!(c.totals.combined().unwrap().played(), 31);
    assert_eq!(
        c.fighter("cagejr").unwrap().online,
        Totals { wins: 7, losses: 2 }
    );
    assert_eq!(
        c.fighter("reptile").unwrap().offline,
        Totals { wins: 1, losses: 8 }
    );
    assert_eq!(c.fighter("reptile").unwrap().online, Totals::default());
    assert_eq!(c.fighters["ZZ"].online.losses, 1);
    assert!(c.fighter("ZZ").is_none());
    assert_eq!(c.fighters.len(), 3);
}
#[test]
fn reject_ambiguous_truncated_oversize_or_inconsistent_sections() {
    let v = example(3);
    for end in 0..v.len() {
        assert!(Career::from_payload(&v[..end]).is_none());
    }
    assert!(Career::from_payload(&example(10)).is_none());
    assert!(Career::from_payload(&[&v[..], &v[..]].concat()).is_none());
    assert!(Career::parse(&vec![0; MAX_BYTES + 1]).is_none());
    assert!(Totals::checked(0, u32::MAX, 1).is_none());
    let mut forged = v.clone();
    let i = anchor(&v, &[57, 3]).unwrap();
    forged[i + 4..i + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Career::from_payload(&forged).is_none());
    let mut repeated = Vec::new();
    map(&mut repeated, 23, &[("CJ", 3), ("CJ", 4)]);
    assert!(Reader(&repeated).characters(23).is_none());
    let mut missing_parent = v.clone();
    let key = b"GM_PLAYER_MATCH_ON\0";
    for (i, w) in v.windows(key.len()).enumerate() {
        if w == key {
            missing_parent[i + 3] = b'X';
        }
    }
    assert!(Career::from_payload(&missing_parent).is_none());
    let mut invalid = v;
    let i = anchor(&invalid, &[59, 3]).unwrap();
    invalid[i..i + 4].fill(0);
    assert!(Career::from_payload(&invalid).is_none());
}

#[test]
fn character_codes_do_not_collide() {
    let mut c = Career {
        totals: Split::default(),
        fighters: BTreeMap::new(),
    };
    for a in b'A'..=b'Z' {
        for b in b'A'..=b'Z' {
            let code = String::from_utf8(vec![a, b]).unwrap();
            let index = c.fighters.len() as u32;
            c.fighters.entry(code).or_default().online.wins = index;
        }
    }
    let ids: std::collections::BTreeSet<_> = crate::names::ROSTER
        .iter()
        .map(|f| c.fighter(f.script).unwrap().online.wins)
        .collect();
    assert_eq!(ids.len(), crate::names::ROSTER.len());
}

#[test]
fn leaderboard_rows_require_the_right_owner_and_complete_consistent_details() {
    use boards::{Board, Readings};
    let owner = crate::history::SteamId::try_from(0x0110_0001_0000_0012).unwrap();
    let mut batch = Readings::new(owner);
    let id = owner.get();
    let mode = Board::Ranked1v1;
    let mut data = [0; 14];
    assert!(!batch.accept(mode, id + 1, 55, &data));
    assert!(!batch.accept(mode, id, 0, &data));
    assert!(!batch.accept(mode, id, 55, &data[..13]));
    assert!(!batch.accept(mode, id, 55, &[0; 15]));
    for field in [1, 2, 6, 8] {
        data[field] = -1;
        assert!(!batch.accept(mode, id, 55, &data));
        data[field] = 0;
    }
    data[8] = 1;
    assert!(!batch.accept(mode, id, 55, &data));
    data[8] = 0;
    data[6] = 1;
    assert!(!batch.accept(mode, id, 55, &data));
    data[6] = 0;
    assert!(batch.accept(mode, id, 55, &data));
    assert!(!batch.accept(mode, id, 44, &data));
    assert_eq!(batch.rows()[&mode].global_rank, 55);
    assert_eq!(batch.rows()[&mode].totals.played(), 0);
    data[1] = 18;
    data[2] = 9;
    data[6] = 6;
    data[8] = 27;
    for board in Board::ALL.into_iter().skip(1) {
        assert!(batch.accept(board, id, 982, &data));
    }
    let bytes = serde_json::to_vec(&batch).unwrap();
    assert_eq!(serde_json::from_slice::<Readings>(&bytes).unwrap(), batch);
    assert_eq!(batch.rows().len(), 7);
    let result = batch.rows()[&Board::Player1v1];
    assert_eq!(
        result.totals,
        Totals {
            wins: 18,
            losses: 9
        }
    );
    assert_eq!(result.best_streak, 6);
    assert_eq!(result.global_rank, 982);
}
