//! Minimal service log (full structured logging is GO-011).
//!
//! Writes only state transitions and errors, never per-sample data, so it
//! is not a continuous disk-I/O source during gameplay. The file is capped
//! at `MAX_BYTES`; when full it is renamed to `.1` and a new one started.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1024 * 1024;

enum Sink {
    File(PathBuf),
    Console,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

/// Log to %ProgramData%\GameOptimizer\logs\service.log (service mode).
pub fn init_file() {
    let dir = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("GameOptimizer")
        .join("logs");
    let sink = match fs::create_dir_all(&dir) {
        Ok(()) => Sink::File(dir.join("service.log")),
        Err(_) => Sink::Console,
    };
    let _ = SINK.set(Mutex::new(sink));
}

/// Log to stderr (console `run` mode).
pub fn init_console() {
    let _ = SINK.set(Mutex::new(Sink::Console));
}

pub fn write(level: &str, message: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("{secs} {level} {message}\n");
    let Some(sink) = SINK.get() else {
        eprint!("{line}");
        return;
    };
    let Ok(sink) = sink.lock() else { return };
    match &*sink {
        Sink::Console => eprint!("{line}"),
        Sink::File(path) => {
            if fs::metadata(path).is_ok_and(|m| m.len() >= MAX_BYTES) {
                let _ = fs::rename(path, path.with_extension("log.1"));
            }
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = file.write_all(line.as_bytes());
            }
        }
    }
}

macro_rules! log_info {
    ($($arg:tt)*) => { $crate::log::write("INFO", &format!($($arg)*)) };
}
macro_rules! log_warn {
    ($($arg:tt)*) => { $crate::log::write("WARN", &format!($($arg)*)) };
}
macro_rules! log_error {
    ($($arg:tt)*) => { $crate::log::write("ERROR", &format!($($arg)*)) };
}
pub(crate) use {log_error, log_info, log_warn};
