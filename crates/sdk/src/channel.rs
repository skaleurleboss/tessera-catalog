//! A mod's line channel with the outside: `tessera send <name> <text>` hands the text to the
//! mod serving `<name>` and prints what it answers. Local only (a named pipe of this
//! machine, remote clients refused).

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};

/// The pipe a channel name is served on.
pub fn pipe_path(name: &str) -> String {
    format!(r"\\.\pipe\tessera.{name}")
}

/// Serves `name` from a new thread: each client sends one line, `handle` answers it (any
/// number of lines), and the client is let go. Clients are answered each on its own
/// thread, so one waiting long does not hold up the others.
pub fn serve<F>(name: &str, handle: F) -> std::io::Result<()>
where
    F: Fn(&str) -> String + Send + Sync + 'static,
{
    serve_until(name, handle).map(|_| ())
}

/// A channel being served, that [`Served::stop`] ends.
pub struct Served {
    name: String,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Served {
    /// Stops taking clients and waits (up to `wait`) for the answers under way. False when one
    /// was still running after that.
    pub fn stop(self, wait: std::time::Duration) -> bool {
        self.stop.store(true, Ordering::SeqCst);
        // The serving thread waits for a client: one wakes it up.
        let _ = std::fs::OpenOptions::new().read(true).write(true).open(pipe_path(&self.name));
        let deadline = std::time::Instant::now() + wait;
        while !self.thread.is_finished() {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.thread.join().is_ok()
    }
}

/// [`serve`], and a handle to stop serving (a mod being unloaded must, its code going away).
pub fn serve_until<F>(name: &str, handle: F) -> std::io::Result<Served>
where
    F: Fn(&str) -> String + Send + Sync + 'static,
{
    let wide: Vec<u16> = pipe_path(name).encode_utf16().chain(Some(0)).collect();
    // A first instance now, so a name already taken is reported to the caller.
    let first = create(&wide, true)?;
    let handle = Arc::new(handle);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let thread = std::thread::spawn(move || {
        let mut pipe = Some(first);
        let mut answering: Vec<std::thread::JoinHandle<()>> = Vec::new();
        while !stopping.load(Ordering::SeqCst) {
            let file = match pipe.take().map_or_else(|| create(&wide, false), Ok) {
                Ok(f) => f,
                Err(_) => break,
            };
            if connect(&file).is_err() || stopping.load(Ordering::SeqCst) {
                continue;
            }
            let handle = handle.clone();
            answering.retain(|t| !t.is_finished());
            answering.push(std::thread::spawn(move || {
                let _ = answer(file, &*handle);
            }));
        }
        for t in answering {
            let _ = t.join();
        }
    });
    Ok(Served { name: name.to_string(), stop, thread })
}

fn create(wide: &[u16], first: bool) -> std::io::Result<File> {
    // SAFETY: a NUL-terminated name; a fresh handle is owned by the File below.
    unsafe {
        let h = CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 },
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            1 << 16,
            1 << 16,
            0,
            std::ptr::null(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(h))
    }
}

fn connect(file: &File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    // SAFETY: a pipe handle owned by `file`.
    if unsafe { ConnectNamedPipe(file.as_raw_handle(), std::ptr::null_mut()) } == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn answer<F: Fn(&str) -> String + ?Sized>(file: File, handle: &F) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    let h = file.as_raw_handle();
    let mut line = String::new();
    BufReader::new(&file).read_line(&mut line)?;
    let mut reply = handle(line.trim_end_matches(['\r', '\n']));
    if !reply.ends_with('\n') {
        reply.push('\n');
    }
    (&file).write_all(reply.as_bytes())?;
    // SAFETY: as above; waits until the client has read the reply.
    unsafe { FlushFileBuffers(h) };
    Ok(())
}
