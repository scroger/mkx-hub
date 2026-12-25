//! Single outstanding page on the panel worker, never on a game thread.
use mkx_ipc::{
    Event,
    overlay::{Page, Request},
};
use std::sync::{
    Mutex,
    mpsc::{SyncSender, sync_channel},
};
use std::time::Duration;

struct Pending {
    request: Request,
    reply: SyncSender<Page>,
}
static RESPONSE: Mutex<Option<Pending>> = Mutex::new(None);

pub(crate) fn deliver(page: Page) -> bool {
    let Ok(mut slot) = RESPONSE.lock() else {
        return false;
    };
    if slot.as_ref().is_some_and(|job| page.matches(&job.request))
        && let Some(job) = slot.take()
    {
        return job.reply.try_send(page).is_ok();
    }
    false
}

pub(super) fn fetch(request: Request) -> Option<Page> {
    if !request.valid() || !crate::ipc::is_connected() || request.session != crate::ipc::listener()
    {
        return None;
    }
    let (reply, rx) = sync_channel(1);
    *RESPONSE.lock().ok()? = Some(Pending {
        request: request.clone(),
        reply,
    });
    crate::ipc::send(Event::Overlay {
        request: Box::new(request),
    });
    let page = rx.recv_timeout(Duration::from_millis(750)).ok();
    RESPONSE.lock().ok()?.take();
    page.filter(|p| p.session == crate::ipc::listener() && crate::ipc::is_connected())
}
