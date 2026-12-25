//! One pending replay. Only the game thread may execute the job.
use mkx_ipc::{Reply, WaitReason};
use std::time::{Duration, Instant};

type Job = Box<dyn FnMut() -> Option<WaitReason> + Send>;

struct Pending {
    id: u64,
    job: Job,
    reason: WaitReason,
    armed: bool,
    confirmed: Instant,
}

#[derive(Default)]
struct Queue {
    pending: Option<Pending>,
    started: Option<u64>,
}

impl Queue {
    fn expire(&mut self, now: Instant) {
        // Request zero is reserved for legacy clients without a heartbeat.
        if self.pending.as_ref().is_some_and(|p| {
            p.id != 0 && now.duration_since(p.confirmed) >= Duration::from_secs(10)
        }) {
            self.pending = None;
        }
    }

    fn post(&mut self, id: u64, job: Job, now: Instant) -> bool {
        self.expire(now);
        if self.pending.as_ref().is_some_and(|p| p.id != 0 || id != 0) {
            return false;
        }
        self.pending = Some(Pending {
            id,
            job,
            reason: WaitReason::Loading,
            armed: id == 0,
            confirmed: now,
        });
        self.started = None;
        true
    }

    fn check(&mut self, id: u64, cancel: bool, now: Instant) -> Reply {
        self.expire(now);
        if self.started == Some(id) {
            return Reply::Started;
        }
        let Some(p) = self.pending.as_mut().filter(|p| p.id == id) else {
            return Reply::Expired;
        };
        if cancel {
            self.pending = None;
            return Reply::Cancelled;
        }
        // The launcher may have cancelled while the plugin validated the file.
        // Never start a tracked request until the first explicit confirmation.
        p.armed = true;
        p.confirmed = now;
        Reply::Pending { reason: p.reason }
    }

    fn tick(&mut self, now: Instant) {
        self.expire(now);
        if let Some(p) = self.pending.as_mut().filter(|p| p.armed) {
            if let Some(reason) = (p.job)() {
                p.reason = reason;
            } else {
                self.started = Some(p.id);
                self.pending = None;
            }
        }
    }
}

#[cfg(windows)]
static QUEUE: std::sync::Mutex<Queue> = std::sync::Mutex::new(Queue {
    pending: None,
    started: None,
});

#[cfg(windows)]
pub(crate) fn post(
    id: u64,
    job: impl FnMut() -> Option<WaitReason> + Send + 'static,
) -> Result<(), String> {
    if QUEUE
        .lock()
        .is_ok_and(|mut q| q.post(id, Box::new(job), Instant::now()))
    {
        Ok(())
    } else {
        Err(mkx_locale::tr!(
            "Другой просмотр уже ожидает запуска.",
            "Another replay is already queued."
        )
        .into())
    }
}

#[cfg(windows)]
pub(crate) fn check(id: u64, cancel: bool) -> Reply {
    QUEUE
        .lock()
        .map_or(Reply::Expired, |mut q| q.check(id, cancel, Instant::now()))
}

#[cfg(windows)]
#[cfg(feature = "in-game-overlay")]
pub(crate) fn return_pending(request: u64) -> bool {
    QUEUE.try_lock().is_ok_and(|q| {
        q.pending.as_ref().is_some_and(|p| {
            p.id == request
                && p.armed
                && p.reason == WaitReason::Returning
                && p.confirmed.elapsed() < Duration::from_secs(10)
        })
    })
}

#[cfg(windows)]
pub(crate) extern "system" fn on_frame(_: u64, _: u64, _: u64, _: u64) {
    crate::playback::on_frame();
    if let Ok(mut q) = QUEUE.try_lock()
        && q.pending.is_some()
    {
        q.tick(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_cannot_remove_another_request() {
        let t = Instant::now();
        let mut q = Queue::default();
        assert!(q.post(1, Box::new(|| Some(WaitReason::Fight)), t));
        q.check(1, false, t);
        q.tick(t);
        assert_eq!(
            q.check(1, false, t),
            Reply::Pending {
                reason: WaitReason::Fight
            }
        );
        assert!(!q.post(2, Box::new(|| None), t));
        assert_eq!(q.check(1, true, t), Reply::Cancelled);
        assert!(q.post(2, Box::new(|| None), t));
        assert_eq!(q.check(1, true, t), Reply::Expired);
        assert_eq!(q.check(0, true, t), Reply::Expired);
        q.check(2, false, t);
        q.tick(t);
        assert_eq!(q.check(2, true, t), Reply::Started);
    }
    #[test]
    fn disconnected_launcher_cannot_start_a_late_replay() {
        let t = Instant::now();
        let mut q = Queue::default();
        assert!(q.post(3, Box::new(|| unreachable!()), t));
        q.tick(t); // No confirmation yet.
        let next = t + Duration::from_secs(9);
        assert!(matches!(q.check(3, false, next), Reply::Pending { .. }));
        let end = next + Duration::from_secs(10);
        q.tick(end);
        assert_eq!(q.check(3, false, end), Reply::Expired);
        assert!(q.post(0, Box::new(|| None), end));
        q.tick(end + Duration::from_secs(30));
        assert_eq!(q.check(0, false, end), Reply::Started);
    }
}
