//! One UI per Windows session. The first pipe handle stays open between requests.
use mkx_locale::tr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError,
        INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
            GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_MESSAGE, PeekNamedPipe,
        },
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

const LIMIT: usize = 65536;
const WAIT: Duration = Duration::from_secs(5);

fn session(pid: u32) -> io::Result<u32> {
    let mut id = 0;
    // SAFETY: valid output pointer.
    if unsafe { ProcessIdToSessionId(pid, &mut id) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(id)
}

fn image(pid: u32) -> io::Result<PathBuf> {
    // SAFETY: opens a query-only process handle, owned on success.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful OpenProcess transferred ownership.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut path = vec![0; LIMIT / 2];
    let mut n = path.len() as u32;
    // SAFETY: n is the capacity in UTF-16 units.
    if unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut n) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(std::ffi::OsString::from_wide(&path[..n as usize]).into())
}

fn peer(pipe: &File, server: bool) -> io::Result<u32> {
    let mut pid = 0;
    let query = if server {
        GetNamedPipeServerProcessId
    } else {
        GetNamedPipeClientProcessId
    };
    // SAFETY: live pipe and valid output pointer.
    if unsafe { query(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let me = std::process::id();
    if session(pid)? != session(me)? || image(pid)? != image(me)? {
        return Err(io::Error::other(tr!(
            "Уже запущена другая копия лаунчера. Закройте её и повторите запуск.",
            "Another copy of the launcher is running. Close it and try again."
        )));
    }
    Ok(pid)
}

// Only poll during a connected transfer. Idle listeners block in ConnectNamedPipe.
fn wait_data(pipe: &File) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let mut bytes = 0;
        // SAFETY: only the available-byte count is requested.
        if unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut bytes,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if bytes != 0 {
            return Ok(());
        }
        if start.elapsed() >= WAIT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn claim(path: Option<&Path>, background: bool) -> io::Result<Option<File>> {
    let name = format!(r"\\.\pipe\MKXHub.UI.{}", session(std::process::id())?);
    let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
    let start = Instant::now();
    loop {
        // SAFETY: terminated name, default security, local synchronous message pipe.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                16,
                LIMIT as u32,
                0,
                null(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: sole owner of the newly created pipe.
            return Ok(Some(unsafe { File::from_raw_handle(handle) }));
        }
        let err = io::Error::last_os_error();
        // A server with the maximum instance count can report BUSY before
        // Windows evaluates FIRST_PIPE_INSTANCE.
        if !matches!(
            err.raw_os_error().map(|n| n as u32),
            Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY)
        ) {
            return Err(err);
        }
        // A login launch must never raise an already running window.
        if background {
            return Ok(None);
        }
        // SQOS with level zero forbids impersonation by the server.
        match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT)
            .open(&name)
        {
            Ok(mut pipe) => {
                let pid = peer(&pipe, true)?;
                // SAFETY: allow only the verified primary process to request focus.
                unsafe {
                    AllowSetForegroundWindow(pid);
                }
                let mut data = vec![1];
                if let Some(path) = path {
                    data.extend(path.as_os_str().encode_wide().flat_map(u16::to_le_bytes));
                }
                if data.len() > LIMIT || pipe.write(&data)? != data.len() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                wait_data(&pipe)?;
                let mut ack = [0];
                pipe.read_exact(&mut ack)?;
                if ack != [1] {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                return Ok(None);
            }
            Err(e)
                if start.elapsed() < WAIT
                    && (e.kind() == io::ErrorKind::NotFound
                        || e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)) =>
            {
                std::thread::sleep(Duration::from_millis(25))
            }
            Err(e) => return Err(e),
        }
    }
}

fn receive(pipe: &mut File) -> io::Result<Option<PathBuf>> {
    peer(pipe, false)?;
    wait_data(pipe)?;
    let mut buf = vec![0; LIMIT];
    let n = pipe.read(&mut buf)?;
    if n.is_multiple_of(2) || buf[0] != 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if n == 1 {
        return Ok(None);
    }
    let units: Vec<_> = buf[1..n]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| u16::from_le_bytes(p))
        .collect();
    let path = PathBuf::from(std::ffi::OsString::from_wide(&units));
    if !path.is_absolute() || units.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(Some(path))
}

pub(crate) fn listen(mut pipe: File, dispatch: impl Fn(Option<PathBuf>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        loop {
            let h = pipe.as_raw_handle();
            // SAFETY: live synchronous pipe, no overlapped state.
            let connected = unsafe {
                ConnectNamedPipe(h, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED
            };
            if connected
                && let Ok(path) = receive(&mut pipe)
                && dispatch(path)
                && pipe.write_all(&[1]).is_ok()
            {
                // Wait for the client to read the acknowledgement before discarding buffers.
                let _ = wait_data(&pipe);
            }
            // SAFETY: keep this handle for the next client, including after a broken connection.
            unsafe {
                DisconnectNamedPipe(h);
            }
        }
    });
}
