//! Real-time, thread-safe progress tracker and bounded live activity log shared by CLI, Web and Desktop.

use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_LOG_LINES: usize = 120;

pub struct ProgressTracker {
    started: Instant,
    files_done: AtomicU64,
    files_total: AtomicU64,
    bytes_done: AtomicU64,
    bytes_total: AtomicU64,
    phase: Mutex<String>,
    current_item: Mutex<String>,
    logs: Mutex<VecDeque<String>>,
}

impl Default for ProgressTracker {
    fn default() -> Self {
        Self::new("starting")
    }
}

impl ProgressTracker {
    pub fn new(initial_phase: &str) -> Self {
        Self {
            started: Instant::now(),
            files_done: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
            phase: Mutex::new(initial_phase.to_owned()),
            current_item: Mutex::new(String::new()),
            logs: Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)),
        }
    }

    pub fn set_phase(&self, phase: &str) {
        if let Ok(mut p) = self.phase.lock() {
            *p = phase.to_owned();
        }
        self.log(phase);
    }

    pub fn set_totals(&self, files: u64, bytes: u64) {
        self.files_total.store(files, Ordering::Relaxed);
        self.bytes_total.store(bytes, Ordering::Relaxed);
    }

    pub fn reset_done(&self) {
        self.files_done.store(0, Ordering::Relaxed);
        self.bytes_done.store(0, Ordering::Relaxed);
    }

    pub fn set_current(&self, item: &str) {
        if let Ok(mut c) = self.current_item.lock() {
            *c = item.to_owned();
        }
    }

    pub fn inc_files(&self, delta: u64) -> u64 {
        self.files_done.fetch_add(delta, Ordering::Relaxed) + delta
    }

    pub fn inc_bytes(&self, delta: u64) -> u64 {
        self.bytes_done.fetch_add(delta, Ordering::Relaxed) + delta
    }

    pub fn sub_bytes(&self, delta: u64) {
        let _ = self
            .bytes_done
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(delta))
            });
    }

    pub fn log(&self, message: impl Into<String>) {
        if let Ok(mut logs) = self.logs.lock() {
            if logs.len() >= MAX_LOG_LINES {
                logs.pop_front();
            }
            let secs = self.started.elapsed().as_secs();
            logs.push_back(format!("[+{secs:>4}s] {}", message.into()));
        }
    }

    pub fn snapshot(&self) -> Value {
        let elapsed = self.started.elapsed().as_secs_f64().max(0.001);
        let files_done = self.files_done.load(Ordering::Relaxed);
        let files_total = self.files_total.load(Ordering::Relaxed);
        let bytes_done = self.bytes_done.load(Ordering::Relaxed);
        let bytes_total = self.bytes_total.load(Ordering::Relaxed);
        let bytes_per_sec = (bytes_done as f64) / elapsed;
        let eta_seconds = if bytes_total > bytes_done && bytes_per_sec > 1.0 {
            Some(((bytes_total - bytes_done) as f64 / bytes_per_sec).round() as u64)
        } else {
            None
        };
        let phase = self.phase.lock().map(|g| g.clone()).unwrap_or_default();
        let current_item = self
            .current_item
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let logs: Vec<String> = self
            .logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();

        json!({
            "phase": phase,
            "current_item": current_item,
            "files_done": files_done,
            "files_total": files_total,
            "bytes_done": bytes_done,
            "bytes_total": bytes_total,
            "elapsed_seconds": (elapsed * 10.0).round() / 10.0,
            "bytes_per_sec": bytes_per_sec.round() as u64,
            "eta_seconds": eta_seconds,
            "logs": logs
        })
    }
}
