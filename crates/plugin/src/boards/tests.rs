use super::*;
use mkx_ipc::{from_line, to_line};
use std::ffi::CStr;

const USER: u64 = 0x0110_0001_0000_0002;

unsafe extern "system" fn find(_: Ptr, name: *const c_char) -> u64 {
    // SAFETY: Reader::find passes a live NUL-terminated board name.
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
    Board::ALL
        .iter()
        .position(|b| b.name().as_bytes() == bytes)
        .map_or(0, |i| i as u64 + 1)
}

unsafe extern "system" fn download(_: Ptr, board: u64, kind: i32, start: i32, end: i32) -> u64 {
    if (kind, start, end) == (1, 0, 0) {
        board + 10
    } else {
        0
    }
}

unsafe extern "system" fn entry(
    _: Ptr,
    handle: u64,
    index: i32,
    row: *mut Row,
    details: *mut i32,
    len: i32,
) -> u8 {
    if index != 0 || len != 14 || handle != 99 {
        return 0;
    }
    // SAFETY: buffers allocated by downloaded for one row and 14 i32s.
    unsafe {
        (*row).user = USER;
        (*row).rank = 576;
        (*row).details = 14;
        *details.add(1) = 5;
        *details.add(2) = 3;
        *details.add(6) = 2;
        *details.add(8) = 8;
    }
    1
}

unsafe extern "system" fn complete(_: Ptr, call: u64, failed: *mut u8) -> u8 {
    if call == 123 {
        // SAFETY: writable byte allocated for the duration of this call.
        unsafe { failed.write(1) }
    }
    u8::from(call != 124)
}

unsafe extern "system" fn result(
    _: Ptr,
    call: u64,
    out: Ptr,
    len: i32,
    kind: i32,
    _: *mut u8,
) -> u8 {
    // SAFETY: output layout and size are selected together by Reader::result.
    unsafe {
        match (kind, len) {
            (1104, 16) if call <= 7 => out.cast::<Found>().write(Found {
                board: call + 100,
                found: 1,
            }),
            (1105, 24) if call >= 111 => out.cast::<Downloaded>().write(Downloaded {
                board: call - 10,
                entries: 99,
                count: match call {
                    118 => 2,
                    119 => 0,
                    _ => 1,
                },
            }),
            _ => return 0,
        }
    }
    1
}

#[test]
fn own_calls_only_and_validate_results_before_ipc() {
    let stats = Stats {
        before_find: [0; 23],
        find: Some(find),
        properties: [0; 4],
        download: Some(download),
        for_users: 0,
        entry: Some(entry),
    };
    let utils = Utils {
        before_app: [0; 9],
        app: None,
        overlay: 0,
        complete: Some(complete),
        failure: 0,
        result: Some(result),
    };
    let mut reader = Reader {
        stats: std::ptr::null_mut(),
        utils: std::ptr::null_mut(),
        s: &stats,
        u: &utils,
        active: || true,
    };
    let handle = |n| NonZeroU64::new(n).unwrap();
    assert!(matches!(reader.found(handle(123)), Poll::Ready(None)));
    assert!(reader.found(handle(124)).is_pending());
    assert!(matches!(
        reader.downloaded(handle(111), handle(102)),
        Poll::Ready(None)
    ));
    assert!(matches!(
        reader.downloaded(handle(118), handle(108)),
        Poll::Ready(None)
    ));
    // A valid download handle does not imply the owner has a row.
    assert!(matches!(
        reader.downloaded(handle(119), handle(109)),
        Poll::Ready(None)
    ));
    let now = Instant::now();
    let mut collection = Collection::new(SteamId::try_from(USER).unwrap(), now);
    for _ in 0..20 {
        assert!(collection.poll(&mut reader, now).is_pending())
    }
    let Poll::Ready(Some(readings)) = collection.poll(&mut reader, now) else {
        panic!()
    };
    assert_eq!(readings.rows().len(), 7);
    for item in readings.rows().values() {
        assert_eq!(
            (
                item.totals.wins,
                item.totals.losses,
                item.best_streak,
                item.global_rank
            ),
            (5, 3, 2, 576)
        );
    }
    let event = Event::Leaderboards {
        session: [1; 16],
        readings,
    };
    let line = to_line(&event);
    assert!(line.len() < 16384);
    assert_eq!(from_line::<Event>(&line).unwrap(), event);
    assert!(!format!("{event:?}").contains(&USER.to_string()));
    assert!(from_line::<Event>(&line.replace("Ranked1v1", "InvalidMode")).is_err());
}
