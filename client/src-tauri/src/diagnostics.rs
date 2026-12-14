//! Persistent diagnostics shared by the host service, tray console and web UI.
//!
//! Black-screen reports are hard to diagnose from a single log line: the useful
//! evidence is the ordering of a codec switch, capture reset, encoder keyframe,
//! decoder first frame and a screenshot taken while the UI still responds. Keep
//! these events in one append-only JSONL file so the standalone monitor can
//! correlate them with process/window state.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const EVENT_FILE: &str = "airhand-diagnostics.jsonl";
const TRACE_FILE: &str = "airhand-trace.log";

static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn unique(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = std::env::var_os("AIRHAND_DIAGNOSTICS_DIR") {
        paths.push(PathBuf::from(dir));
    }
    // The installed host runs as SYSTEM and can write beside the executable
    // (the same place as config.toml). A non-elevated tray process may not be
    // able to, so it falls back to its own LocalAppData directory.
    if let Some(parent) = crate::config::path().and_then(|p| p.parent().map(Path::to_path_buf)) {
        paths.push(parent.join("diagnostics"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        paths.push(PathBuf::from(local).join("Airhand").join("diagnostics"));
    }
    paths.push(std::env::temp_dir().join("Airhand").join("diagnostics"));
    unique(paths)
}

fn writable_dir() -> Option<&'static Path> {
    DIR.get_or_init(|| {
        for dir in candidates() {
            if fs::create_dir_all(&dir).is_err() {
                continue;
            }
            let probe = dir.join(".write-test");
            if OpenOptions::new()
                .create(true)
                .append(true)
                .open(&probe)
                .is_ok()
            {
                let _ = fs::remove_file(probe);
                return Some(dir);
            }
        }
        None
    })
    .as_deref()
}

pub fn directory() -> Option<PathBuf> {
    writable_dir().map(Path::to_path_buf)
}

fn append(name: &str, bytes: &[u8]) {
    let Some(dir) = writable_dir() else { return };
    let Ok(_guard) = WRITE_LOCK.lock() else {
        return;
    };
    let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))
    else {
        return;
    };
    let _ = file.write_all(bytes);
    let _ = file.flush();
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

/// Append one structured event. `data` must not contain authentication codes,
/// resume tokens or clipboard contents.
pub fn event(role: &str, event: &str, data: Value) {
    let record = json!({
        "schema": 1,
        "ts_ms": now_ms(),
        "pid": std::process::id(),
        "role": role,
        "event": event,
        "data": data,
    });
    let mut line = serde_json::to_vec(&record).unwrap_or_default();
    line.push(b'\n');
    append(EVENT_FILE, &line);
}

pub fn host_event(event: &str, data: Value) {
    self::event("host", event, data);
}

pub fn controller_event(event: &str, data: Value) {
    self::event("controller", event, data);
}

/// `tracing` writes one complete event into a fresh writer, so buffering here
/// preserves line atomicity even when the service and tray write concurrently.
#[derive(Default)]
pub struct TraceWriter(Vec<u8>);

impl Write for TraceWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for TraceWriter {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            append(TRACE_FILE, &self.0);
        }
    }
}

pub fn trace_writer() -> TraceWriter {
    TraceWriter::default()
}

/// Used by the Windows service's existing OutputDebugString writer.
pub fn trace_bytes(bytes: &[u8]) {
    append(TRACE_FILE, bytes);
}

pub fn info() -> Value {
    json!({
        "directory": directory().map(|p| p.to_string_lossy().into_owned()),
        "events": directory().map(|p| p.join(EVENT_FILE).to_string_lossy().into_owned()),
        "trace": directory().map(|p| p.join(TRACE_FILE).to_string_lossy().into_owned()),
    })
}
