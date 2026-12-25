//! Nonblocking collection of one local user's rows, driven by the event worker.
//! The client owns the Steam callback loop. We may poll only calls we started.
use mkx_record::{
    career::boards::{Board, Readings},
    history::SteamId,
};
use std::{
    num::NonZeroU64,
    task::Poll,
    time::{Duration, Instant},
};

/// No global enumeration, arbitrary user lookup or write operations.
pub trait Source {
    /// Check the original session and account generation, including A → B → A.
    fn active(&self, owner: SteamId) -> bool;
    fn find(&mut self, board: Board) -> Option<NonZeroU64>;
    fn found(&mut self, call: NonZeroU64) -> Poll<Option<NonZeroU64>>;
    fn download_self(&mut self, handle: NonZeroU64) -> Option<NonZeroU64>;
    /// Accept only a single entry for this exact leaderboard.
    fn downloaded(&mut self, call: NonZeroU64, handle: NonZeroU64) -> Poll<Option<Entry>>;
}

pub struct Entry {
    pub owner: SteamId,
    pub rank: i32,
    pub details: [i32; 14],
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Entry(<local>)")
    }
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Start,
    Finding(NonZeroU64),
    Downloading {
        call: NonZeroU64,
        handle: NonZeroU64,
    },
}

#[derive(Debug)]
pub struct Collection {
    results: Option<Readings>,
    next: usize,
    step: Step,
    started: Instant,
}

impl Collection {
    pub fn new(owner: SteamId, now: Instant) -> Self {
        Self {
            results: Some(Readings::new(owner)),
            next: 0,
            step: Step::Start,
            started: now,
        }
    }

    /// No waiting or retries. An outstanding call at the deadline ends this
    /// batch, preserving completed rows. Account changes discard all results.
    pub fn poll(&mut self, source: &mut impl Source, now: Instant) -> Poll<Option<Readings>> {
        let Some(results) = &mut self.results else {
            return Poll::Ready(None);
        };
        let owner = results.owner();
        if !source.active(owner) {
            self.results = None;
            return Poll::Ready(None);
        }
        if now.saturating_duration_since(self.started) >= Duration::from_secs(30) {
            return Poll::Ready(self.results.take());
        }
        let board = Board::ALL[self.next];
        let pending = match self.step {
            Step::Start => source.find(board).map(Step::Finding),
            Step::Finding(call) => match source.found(call) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(handle)) if source.active(owner) => source
                    .download_self(handle)
                    .map(|call| Step::Downloading { call, handle }),
                Poll::Ready(_) => None,
            },
            Step::Downloading { call, handle } => {
                match source.downloaded(call, handle) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Some(row)) => {
                        results.accept(board, row.owner.get(), row.rank, &row.details);
                    }
                    Poll::Ready(None) => {}
                }
                None
            }
        };
        if !source.active(owner) {
            self.results = None;
            return Poll::Ready(None);
        }
        if let Some(step) = pending {
            self.step = step;
        } else {
            self.next += 1;
            if self.next == Board::ALL.len() {
                return Poll::Ready(self.results.take());
            }
            self.step = Step::Start;
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn user(n: u64) -> SteamId {
        SteamId::try_from(0x0110_0001_0000_0000 + n).unwrap()
    }
    #[derive(Default)]
    struct Mock {
        expired: bool,
        freeze: bool,
        calls: usize,
        wrong_user: bool,
    }
    impl Source for Mock {
        fn active(&self, owner: SteamId) -> bool {
            !self.expired && owner == user(1)
        }
        fn find(&mut self, board: Board) -> Option<NonZeroU64> {
            assert_eq!(board, Board::ALL[self.calls]);
            self.calls += 1;
            if board == Board::KOTH {
                return None;
            }
            NonZeroU64::new(self.calls as u64)
        }
        fn found(&mut self, call: NonZeroU64) -> Poll<Option<NonZeroU64>> {
            assert_eq!(call.get(), self.calls as u64);
            if self.calls == 4 {
                return Poll::Ready(None);
            }
            Poll::Ready(NonZeroU64::new(call.get() + 10))
        }
        fn download_self(&mut self, handle: NonZeroU64) -> Option<NonZeroU64> {
            assert_eq!(handle.get(), 10 + self.calls as u64);
            NonZeroU64::new(handle.get() + 20)
        }
        fn downloaded(&mut self, call: NonZeroU64, handle: NonZeroU64) -> Poll<Option<Entry>> {
            assert_eq!(call.get(), handle.get() + 20);
            if self.freeze {
                return Poll::Pending;
            }
            Poll::Ready(Some(Entry {
                owner: user(if self.wrong_user { 2 } else { 1 }),
                rank: 22,
                details: [0; 14],
            }))
        }
    }

    #[test]
    fn unavailable_modes_do_not_block_later_boards_or_change_their_rank() {
        let now = Instant::now();
        let mut batch = Collection::new(user(1), now);
        let mut source = Mock::default();
        for _ in 0..21 {
            source.wrong_user = source.calls == 5;
            if let Poll::Ready(rows) = batch.poll(&mut source, now) {
                let rows = rows.unwrap();
                assert_eq!(source.calls, 7);
                assert_eq!(
                    rows.rows().keys().copied().collect::<Vec<_>>(),
                    [
                        Board::Ranked1v1,
                        Board::Player1v1,
                        Board::RankedTeam,
                        Board::CompetitiveLadder
                    ]
                );
                assert!(rows.rows().values().all(|v| v.global_rank == 22));
                assert_eq!(batch.poll(&mut source, now), Poll::Ready(None));
                return;
            }
        }
        panic!("collector did not finish")
    }

    #[test]
    fn timed_out_download_keeps_prior_rows_but_session_change_discards_everything() {
        let now = Instant::now();
        for expired in [true, false] {
            let mut batch = Collection::new(user(1), now);
            let mut source = Mock::default();
            for _ in 0..5 {
                assert!(batch.poll(&mut source, now).is_pending())
            }
            source.freeze = true;
            assert!(
                batch
                    .poll(&mut source, now + Duration::from_secs(29))
                    .is_pending()
            );
            source.expired = expired;
            let Poll::Ready(result) = batch.poll(&mut source, now + Duration::from_secs(30)) else {
                panic!()
            };
            assert_eq!(result.map(|r| r.rows().len()), (!expired).then_some(1));
            source.freeze = false;
            source.expired = false;
            assert_eq!(batch.poll(&mut source, now), Poll::Ready(None));
            assert_eq!(source.calls, 2);
        }
    }
}
