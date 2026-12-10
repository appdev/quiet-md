//! Files opened while Quiet runs go to the copy already running (#436). Windows'
//! Open With and Linux's desktop entry start a new process for each file; macOS
//! sends them to the running app itself (`on_open_urls`), so this is Windows and Linux only.
//! Every copy listens (a named pipe, or a socket in `$XDG_RUNTIME_DIR`), one per user,
//! program and library; a copy started with files hands them to the one listening
//! and quits. Started with nothing, a copy opens as before: builds tested side by
//! side may share a library (`main`).

/// What came from copies started later, for `Incoming::deliver`.
#[cfg(any(windows, target_os = "linux"))]
static RECEIVED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Paths and links as sent: UTF-8, each ended by a NUL.
fn encode(args: &[String]) -> Vec<u8> { args.iter().flat_map(|a| a.bytes().chain([0])).collect() }

fn decode(bytes: &[u8]) -> Vec<String> {
    bytes.split(|b| *b == 0).filter(|a| !a.is_empty()).filter_map(|a| String::from_utf8(a.to_vec()).ok()).collect()
}

/// The pipe's or socket's name: the user, the program (an AppImage's mount moves each run,
/// so by the file it was started from) and the library.
fn key(user: &str, program: &str, home: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{user}\0{program}\0{home}"));
    format!("quiet-md-{}", digest[..8].iter().map(|b| format!("{b:02x}")).collect::<String>())
}

#[cfg(any(windows, target_os = "linux"))]
fn own_key() -> String {
    let program = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_default();
    let program = program.to_string_lossy();
    // Windows names a file in any case
    #[cfg(windows)]
    let program = program.to_lowercase();
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    let home = std::env::var_os("QUIET_MD_HOME").map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    key(&user, &program, &home)
}

/// Hands `args` to a running copy; true when one took them.
#[cfg(any(windows, target_os = "linux"))]
pub fn hand_over(args: &[String]) -> bool {
    !args.is_empty() && send(&encode(args)).inspect_err(|e| crate::logging::write(&format!("no running copy took the files: {e}"))).is_ok()
}

/// Listens for later copies' files, in the background.
#[cfg(any(windows, target_os = "linux"))]
pub fn listen() { let _ = std::thread::Builder::new().name("single-instance".into()).spawn(serve); }

/// Files and links later copies handed over since the last call.
#[cfg(any(windows, target_os = "linux"))]
pub fn take() -> Vec<String> { RECEIVED.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default() }

#[cfg(any(windows, target_os = "linux"))]
fn receive(mut from: impl std::io::Read) {
    use std::io::Read;
    let mut bytes = Vec::new();
    if from.by_ref().take(1 << 20).read_to_end(&mut bytes).is_ok() && let Ok(mut r) = RECEIVED.lock() { r.extend(decode(&bytes)); }
    crate::local_files::arrived();
}

#[cfg(target_os = "linux")]
fn socket() -> Option<std::path::PathBuf> {
    // only the user can enter it; without it, no handoff
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|d| std::path::PathBuf::from(d).join(format!("{}.sock", own_key())))
}

#[cfg(target_os = "linux")]
fn send(bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut s = std::os::unix::net::UnixStream::connect(socket().ok_or(std::io::ErrorKind::NotFound)?)?;
    s.write_all(bytes)?;
    s.shutdown(std::net::Shutdown::Write)
}

#[cfg(target_os = "linux")]
fn serve() {
    use std::os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}};
    let Some(path) = socket() else { return };
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        // Left by a copy that crashed: nothing answers.
        Err(_) if UnixStream::connect(&path).is_err() => {
            let _ = std::fs::remove_file(&path);
            match UnixListener::bind(&path) { Ok(l) => l, Err(_) => return }
        }
        // another copy listens
        Err(_) => return,
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    for s in listener.incoming().flatten() { receive(s); }
}

#[cfg(windows)]
fn pipe() -> String { format!(r"\\.\pipe\{}", own_key()) }

#[cfg(windows)]
fn send(bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::windows::io::AsRawHandle;
    let name = pipe();
    let mut tries = 0;
    let mut f = loop {
        match std::fs::OpenOptions::new().write(true).open(&name) {
            // every instance busy for a moment (ERROR_PIPE_BUSY)
            Err(e) if e.raw_os_error() == Some(231) && tries < 20 => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(50)); }
            r => break r?,
        }
    };
    // Started by the user, this copy may bring a window forward; it lets the running one.
    unsafe {
        let mut pid = 0u32;
        if windows::Win32::System::Pipes::GetNamedPipeServerProcessId(windows::Win32::Foundation::HANDLE(f.as_raw_handle() as _), &mut pid).is_ok() {
            let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
        }
    }
    f.write_all(bytes)
}

#[cfg(windows)]
fn serve() {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::{Foundation::ERROR_PIPE_CONNECTED, Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND}, System::Pipes::*};
    let name: Vec<u16> = pipe().encode_utf16().chain([0]).collect();
    // The first instance claims the name: another copy listening already keeps it. A pipe goes
    // with its process, so none is left behind. The default security lets only this user write.
    let create = |first: bool| unsafe {
        let flags = if first { PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_INBOUND };
        let h = CreateNamedPipeW(windows::core::PCWSTR(name.as_ptr()), flags, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 0, 64 * 1024, 0, None);
        (!h.is_invalid()).then_some(h)
    };
    let Some(mut next) = create(true) else { return };
    loop {
        let connected = unsafe { ConnectNamedPipe(next, None) };
        if connected.is_err_and(|e| e.code() != windows::core::HRESULT::from_win32(ERROR_PIPE_CONNECTED.0)) {
            unsafe { let _ = windows::Win32::Foundation::CloseHandle(next); }
            match create(false) { Some(h) => { next = h; continue } None => return }
        }
        let current = next;
        // the next instance waits before this one is read, so a copy never finds none
        let Some(h) = create(false) else { receive(unsafe { std::fs::File::from_raw_handle(current.0 as _) }); return };
        next = h;
        receive(unsafe { std::fs::File::from_raw_handle(current.0 as _) });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn handoff_round_trips() {
        let args: Vec<String> = [r"C:\Users\韩梅梅\笔记\会议 记录.md", "/home/u/Notes/naïve 📝.md", "qingyumd://open?path=a%20b"].map(String::from).into();
        assert_eq!(super::decode(&super::encode(&args)), args);
        assert!(super::decode(&super::encode(&[])).is_empty());
        // a broken path is dropped, the rest kept
        assert_eq!(super::decode(b"/a.md\0\xff\xfe\0/b.md\0"), ["/a.md", "/b.md"]);
    }

    #[test]
    fn one_name_per_user_program_and_library() {
        let k = super::key("u", "/opt/Quiet.AppImage", "");
        assert_eq!(k, super::key("u", "/opt/Quiet.AppImage", ""));
        assert!(k.starts_with("quiet-md-") && k.len() == 25 && k.is_ascii());
        assert_ne!(k, super::key("v", "/opt/Quiet.AppImage", ""));
        assert_ne!(k, super::key("u", "/opt/Other.AppImage", ""));
        assert_ne!(k, super::key("u", "/opt/Quiet.AppImage", "/tmp/lib"));
    }
}
