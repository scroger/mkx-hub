//! User-selected connection to WB for this verified MK10 session only.
//! The application retains the original host, TLS and application protocol.
//! Do not make any changes to Steam, Windows DNS or the hosts file.
use core::ffi::{CStr, c_void};
use mkx_ipc::relay::{self, Server};
use std::net::Ipv4Addr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};
use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::Networking::{WinHttp::*, WinSock::*};
use windows_sys::core::{PCSTR, PCWSTR};

mod game;

const SWARM: u8 = 1;
const CHAT: u8 = 2;
const EVENT: u8 = 4;
const REJECTED: u8 = 8;
const UNSUPPORTED: u8 = 16;

struct Route {
    #[cfg(feature = "in-game-overlay")]
    preset_label: Option<[String; 2]>,
    host: Vec<u8>,
    wide: Vec<u16>,
}

impl Route {
    fn new(_server: Server, ip: Ipv4Addr) -> Self {
        let address = ip.to_string();
        Self {
            // Only show built-in addresses on screen. Prepare the text once per session.
            #[cfg(feature = "in-game-overlay")]
            preset_label: match _server {
                Server::First => Some(["Сервер MKX Hub", "MKX Hub server"]),
                Server::Custom => None,
            }
            .map(|labels| labels.map(|label| format!("WB · {label} · {address}"))),
            host: address.bytes().chain([0]).collect(),
            wide: address.encode_utf16().chain([0]).collect(),
        }
    }
}

static ACTIVE: OnceLock<Route> = OnceLock::new();
static REPORTED: AtomicU8 = AtomicU8::new(0);

/// # Safety
/// Caller has verified the full Steam executable and reserved the local
/// game session. The plugin remains loaded until that process terminates.
pub(crate) unsafe fn start(base: usize, json: &[u8]) {
    let Some((server, ip)) = relay::selection(json) else {
        return;
    };
    let route = Route::new(server, ip);
    // SAFETY: only called from the verified MK10 startup path above.
    if !unsafe { game::enable(base) } {
        REPORTED.store(UNSUPPORTED, Ordering::Relaxed);
        mkx_log::log!("WB relay: game integration unavailable, using default route");
        return;
    }
    // Before publication the three call sites pass through unchanged.
    if ACTIVE.set(route).is_ok() {
        mkx_log::log!("WB relay: {:?}, waiting for game requests", server);
    }
}

fn first(service: u8) {
    if REPORTED.fetch_or(service, Ordering::Relaxed) & service == 0 {
        mkx_log::log!(
            "WB relay: {}",
            match service {
                CHAT => "chat address selected",
                SWARM => "swarm address selected",
                EVENT => "event address selected",
                _ => "WinHTTP declined the address, using default route",
            }
        );
    }
}

#[cfg(feature = "in-game-overlay")]
pub(crate) fn status(english: bool) -> &'static str {
    let flags = REPORTED.load(Ordering::Relaxed);
    let text = |ru, en| if english { en } else { ru };
    if flags & UNSUPPORTED != 0 {
        return text("WB · Недоступно", "WB · Relay unavailable");
    }
    if flags & REJECTED != 0 {
        return text("WB · Ошибка", "WB · Relay error");
    }
    match ACTIVE.get() {
        Some(route) => route
            .preset_label
            .as_ref()
            .map(|labels| labels[usize::from(english)].as_str())
            .unwrap_or_else(|| text("WB · Свой IP", "WB · Custom IP")),
        None => text("WB · Как в Windows", "WB · Windows settings"),
    }
}

// Compare only the authority of an HTTPS request. Never retain or log
// path segments, headers, request bodies or URL parameters.
fn service(url: &[u16]) -> Option<u8> {
    let slash = url.get(8..)?.iter().position(|&x| x == b'/' as u16)?;
    let authority = &url[..8 + slash];
    let matches = |target: &str| {
        authority.len() == target.len()
            && authority
                .iter()
                .zip(target.bytes())
                .all(|(&c, b)| c <= 127 && (c as u8).eq_ignore_ascii_case(&b))
    };
    if matches("https://malcolm-prod-swarm.wbplay.com:43000") {
        Some(SWARM)
    } else if matches("https://malcolm-prod-event.wbplay.com")
        || matches("https://malcolm-prod-event.wbplay.com:443")
    {
        Some(EVENT)
    } else {
        None
    }
}

unsafe fn choose_http(request: *mut c_void, route: &Route) {
    let mut url = [0u16; 2048];
    let mut len = std::mem::size_of_val(&url) as u32;
    // SAFETY: request belongs to this caller, and len is the writable byte count.
    if unsafe {
        WinHttpQueryOption(
            request,
            WINHTTP_OPTION_URL,
            url.as_mut_ptr().cast(),
            &mut len,
        )
    } == 0
    {
        return;
    }
    let Some(value) = url.get(..len as usize / 2) else {
        return;
    };
    let Some(which) = service(value) else {
        return;
    };
    // SAFETY: the UTF-16 address includes its terminator. Only select the
    // resolution destination. Certificate and security options are untouched.
    let set = unsafe {
        WinHttpSetOption(
            request,
            WINHTTP_OPTION_RESOLUTION_HOSTNAME,
            route.wide.as_ptr().cast(),
            std::mem::size_of_val(route.wide.as_slice()) as u32,
        )
    };
    first(if set == 0 { REJECTED } else { which });
}

unsafe extern "system" fn open_request(
    connection: *mut c_void,
    verb: PCWSTR,
    path: PCWSTR,
    version: PCWSTR,
    referrer: PCWSTR,
    accept: *const PCWSTR,
    flags: WINHTTP_OPEN_REQUEST_FLAGS,
) -> *mut c_void {
    // SAFETY: exact WinHTTP ABI; the plugin uses its own unmodified import.
    let request =
        unsafe { WinHttpOpenRequest(connection, verb, path, version, referrer, accept, flags) };
    if !request.is_null()
        && flags & WINHTTP_FLAG_SECURE != 0
        && let Some(route) = ACTIVE.get()
    {
        // SAFETY: same thread, before handing the new request to the game.
        unsafe {
            let error = GetLastError();
            choose_http(request, route);
            SetLastError(error);
        }
    }
    request
}

unsafe fn chat_name(name: PCSTR) -> PCSTR {
    if !name.is_null()
        && let Some(route) = ACTIVE.get()
    {
        // SAFETY: the two Winsock calls take a NUL-terminated name or null.
        let bytes = unsafe { CStr::from_ptr(name.cast()) }.to_bytes();
        if bytes.eq_ignore_ascii_case(relay::CHAT.as_bytes()) {
            first(CHAT);
            return route.host.as_ptr();
        }
    }
    name
}

unsafe extern "system" fn resolve(
    name: PCSTR,
    service: PCSTR,
    hints: *const ADDRINFOA,
    result: *mut *mut ADDRINFOA,
) -> i32 {
    // SAFETY: same Winsock ABI. Only the exact chat destination can use the
    // static numeric name. Winsock retains ownership of all result buffers.
    unsafe {
        let name = if service.is_null() || CStr::from_ptr(service.cast()).to_bytes() == b"5252" {
            chat_name(name)
        } else {
            name
        };
        getaddrinfo(name, service, hints, result)
    }
}

unsafe extern "system" fn lookup(name: PCSTR) -> *mut HOSTENT {
    // SAFETY: the WSA implementation owns the returned per-thread HOSTENT.
    unsafe { gethostbyname(chat_name(name)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "in-game-overlay")]
    #[test]
    fn overlay_shows_the_selected_preset_but_keeps_manual_ips_private() {
        let ip = Ipv4Addr::new(192, 0, 2, 123);
        let labels = Route::new(Server::First, ip).preset_label.unwrap();
        assert_eq!(labels[0], format!("WB · Сервер MKX Hub · {ip}"));
        assert_eq!(labels[1], format!("WB · MKX Hub server · {ip}"));
        assert!(Route::new(Server::Custom, ip).preset_label.is_none());
    }

    #[test]
    fn exact_services_and_ports_only() {
        for (value, expected) in [
            (
                "https://malcolm-prod-swarm.wbplay.com:43000/path",
                Some(SWARM),
            ),
            ("HTTPS://MALCOLM-PROD-EVENT.WBPLAY.COM/path", Some(EVENT)),
            (
                "https://malcolm-prod-event.wbplay.com:443/path",
                Some(EVENT),
            ),
            ("https://malcolm-prod-swarm.wbplay.com/", None),
            ("http://malcolm-prod-swarm.wbplay.com:43000/", None),
            (
                "https://malcolm-prod-swarm.wbplay.com:43000@other.invalid/",
                None,
            ),
            ("https://malcolm-prod-event.wbplay.com.other.invalid/", None),
            ("https://malcolm-prod-event.wbplay.com:43000/", None),
            ("https://other.invalid/malcolm-prod-event.wbplay.com", None),
            ("https://event.wbinsights.com/", None),
            ("https://steamcommunity.com/", None),
            ("", None),
        ] {
            assert_eq!(
                service(&value.encode_utf16().collect::<Vec<_>>()),
                expected,
                "{value}"
            );
        }
    }
}
