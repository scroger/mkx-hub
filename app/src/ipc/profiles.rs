//! Serialize profile and save refreshes away from IPC, UI and render threads.
use mkx_archive::profiles::Selection;
use mkx_record::career::boards::Readings;
use mkx_record::history::{GameProfile, SteamId};
use std::sync::{LazyLock, Mutex};

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) fn profile_revision() -> u64 {
    CHANGES.load(std::sync::atomic::Ordering::Acquire)
}

#[derive(Clone, PartialEq, Eq)]
enum Job {
    Live([u8; 16], GameProfile),
    AfterExit(SteamId),
    Boards([u8; 16], Readings),
}

#[derive(Default)]
struct State {
    selection: Selection,
    // Used only to re-read the owner's save after game exit. Never used to
    // attribute a match, choose a profile or establish an active connection.
    last: Option<SteamId>,
    revision: u64,
    current: Option<Job>,
    pending: bool,
    boards: Option<Readings>,
    running: bool,
}

impl State {
    fn disconnect(&mut self) {
        self.selection.confirm(None);
        self.boards = None;
        if matches!(self.current, Some(Job::Live(..))) {
            self.revision = self.revision.wrapping_add(1);
            self.current = None;
            self.pending = false;
        }
    }

    /// The caller starts one worker only when the queue transitions from idle.
    fn request(&mut self, job: Job) -> bool {
        if let Job::Live(_, p) = &job {
            self.last = Some(p.id);
            self.selection.confirm(Some(p.id));
        }
        if self.current.as_ref() == Some(&job) {
            return false;
        }
        let same_owner = matches!((&self.current, &job),
            (Some(Job::Live(old, before)), Job::Live(new, after))
                if old == new && before.id == after.id);
        // A late persona name is an update within the same session.
        if !same_owner {
            self.revision = self.revision.wrapping_add(1);
            self.boards = None;
        }
        self.current = Some(job);
        self.pending = true;
        !std::mem::replace(&mut self.running, true)
    }

    fn exit(&mut self) -> bool {
        self.disconnect();
        self.last
            .take()
            .is_some_and(|id| self.request(Job::AfterExit(id)))
    }

    fn enqueue_boards(&mut self, session: [u8; 16], rows: &Readings) -> bool {
        let Some(Job::Live(key, user)) = &self.current else {
            return false;
        };
        if session != *key || user.id != rows.owner() || rows.rows().is_empty() {
            return false;
        }
        self.boards = Some(rows.clone());
        !std::mem::replace(&mut self.running, true)
    }

    fn next(&mut self) -> Option<(u64, Job)> {
        // A fast reply must wait for profile confirmation, never replace it.
        if self.pending {
            self.pending = false;
            return Some((self.revision, self.current.clone()?));
        }
        if let Some(Job::Live(session, _)) = &self.current {
            if let Some(rows) = self.boards.take() {
                return Some((self.revision, Job::Boards(*session, rows)));
            }
        } else {
            self.current = None;
        }
        self.running = false;
        None
    }
}

pub(crate) fn game_account() -> Option<u32> {
    STATE
        .lock()
        .ok()?
        .selection
        .game()
        .map(|id| id.get() as u32)
}
pub(crate) fn disconnect_profile() {
    if let Ok(mut state) = STATE.lock() {
        state.disconnect();
    }
}
pub(crate) fn game_exited() {
    if STATE.lock().is_ok_and(|mut s| s.exit()) {
        std::thread::spawn(work);
    }
}
fn valid(session: [u8; 16]) -> bool {
    mkx_game::session::Session::current(&crate::settings::data_dir())
        .and_then(|s| s.for_client(std::process::id()))
        == Some(session)
}

pub(crate) fn profile(session: [u8; 16], current: Option<&GameProfile>) {
    let Some(user) = current.filter(|p| p.valid() && valid(session)) else {
        mkx_log::log!(
            "game profile: {}",
            if current.is_some() {
                "rejected"
            } else {
                "not confirmed"
            }
        );
        disconnect_profile();
        return;
    };
    mkx_log::log!("game profile: confirmed");
    if STATE
        .lock()
        .is_ok_and(|mut s| s.request(Job::Live(session, user.clone())))
    {
        std::thread::spawn(work);
    }
}

pub(crate) fn leaderboards(session: [u8; 16], rows: &Readings) {
    if STATE
        .lock()
        .is_ok_and(|mut s| s.enqueue_boards(session, rows))
    {
        std::thread::spawn(work);
    }
}

fn work() {
    struct Finished;
    impl Drop for Finished {
        fn drop(&mut self) {
            CHANGES.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
    }
    let _finished = Finished;
    loop {
        let Some((revision, job)) = STATE.lock().ok().and_then(|mut s| s.next()) else {
            return;
        };
        let current = || STATE.lock().is_ok_and(|s| s.revision == revision);
        let active = || {
            current()
                && match &job {
                    Job::Live(session, _) | Job::Boards(session, _) => valid(*session),
                    Job::AfterExit(_) => true,
                }
        };
        let home = crate::settings::history_dir();
        let owner = match &job {
            Job::Live(_, user) => {
                let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                else {
                    continue;
                };
                if !retry(current, || {
                    mkx_archive::profiles::confirm(&home, user, now.as_secs() as i64, active)
                        .is_ok()
                }) {
                    if active() {
                        mkx_log::log!("could not save local game profile");
                    }
                    continue;
                }
                mkx_log::log!("game profile: saved");
                user.id
            }
            Job::Boards(_, rows) => {
                if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                {
                    retry(current, || {
                        mkx_archive::career::boards::publish(
                            &home,
                            rows.owner(),
                            rows,
                            now.as_secs() as i64,
                            active,
                        )
                        .is_ok()
                    });
                }
                continue;
            }
            Job::AfterExit(id) => *id,
        };
        if let Some(steam) = crate::win::steam_path() {
            retry(current, || {
                mkx_archive::career::refresh(&home, &steam, owner, active).is_ok()
            });
        }
    }
}

fn retry(active: impl Fn() -> bool, action: impl Fn() -> bool) -> bool {
    for delay in [0, 250, 1000, 3000] {
        // Check the revision while waiting so B never waits seconds for A.
        for _ in 0..delay / 50 {
            if !active() {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !active() {
            return false;
        }
        if action() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    fn live(n: u64) -> Job {
        Job::Live(
            [1; 16],
            GameProfile {
                id: SteamId::try_from(0x0110_0001_0000_0000 + n).unwrap(),
                name: None,
            },
        )
    }
    #[test]
    fn rows_follow_confirmation_and_cannot_survive_reconnect_or_an_account_change() {
        let mut s = State::default();
        let Job::Live(session, user) = live(1) else {
            unreachable!()
        };
        let mut rows = Readings::new(user.id);
        assert!(rows.accept(
            mkx_record::career::boards::Board::KOTH,
            user.id.get(),
            19,
            &[0; 14]
        ));
        assert!(!s.enqueue_boards(session, &rows));
        assert!(s.request(live(1)));
        assert!(!s.enqueue_boards(session, &rows));
        let mut named = user.clone();
        named.name = Some("Test".into());
        let update = Job::Live(session, named);
        assert!(!s.request(update.clone()));
        let (revision, job) = s.next().unwrap();
        assert!(job == update);
        assert!(s.next().unwrap().1 == Job::Boards(session, rows.clone()));
        assert!(s.next().is_none());
        assert!(!s.enqueue_boards([2; 16], &rows));
        assert!(s.enqueue_boards(session, &rows));
        assert!(!s.request(live(2)));
        assert!(!s.enqueue_boards(session, &rows));
        assert!(!s.request(live(1)));
        assert_ne!(revision, s.next().unwrap().0);
        assert!(s.next().is_none());
        assert!(s.enqueue_boards(session, &rows));
        s.disconnect();
        assert!(s.next().is_none());
        assert!(!s.enqueue_boards(session, &rows));
    }

    #[test]
    fn only_latest_live_refresh_runs_then_one_exit_read() {
        let mut s = State::default();
        assert!(!s.exit());
        assert!(s.request(live(1)));
        let (first, _) = s.next().unwrap();
        assert!(!s.request(live(1)));
        assert_eq!(s.revision, first);
        assert!(!s.request(live(2)));
        assert!(!s.request(live(1)));
        let (revision, job) = s.next().unwrap();
        assert_ne!(revision, first);
        assert!(job == live(1));
        let owner = s.selection.game().unwrap();
        s.disconnect();
        assert!(s.selection.game().is_none());
        assert!(!s.exit());
        s.disconnect();
        assert!(s.next().unwrap().1 == Job::AfterExit(owner));
        assert!(s.next().is_none());
        assert!(!s.exit());
        assert!(s.request(live(2)));
        s.next().unwrap();
        assert!(s.next().is_none());
        assert!(s.exit());
        assert!(!s.request(live(1)));
        assert!(s.next().unwrap().1 == live(1));
    }
}
