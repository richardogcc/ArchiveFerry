use crate::progress::ProgressTracker;
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const IO_BUF_BYTES: usize = 512 * 1024;

pub struct Content {
    pub sha: String,
    pub blake: String,
    pub json: Vec<u8>,
    pub prefix: Vec<u8>,
}

pub fn stream(
    input: &mut dyn Read,
    size: u64,
    out: &mut dyn Write,
    capture: bool,
) -> Result<Content> {
    stream_internal(input, size, out, capture, true, None, None, None)
}

pub fn stream_controlled(
    input: &mut dyn Read,
    size: u64,
    out: &mut dyn Write,
    capture: bool,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<Content> {
    stream_internal(
        input,
        size,
        out,
        capture,
        true,
        max_bytes_per_sec,
        progress,
        cancel,
    )
}

/// Faster streaming pass for preflight, copy, and destination readback verification where
/// only SHA-256 is required (skips redundant BLAKE3 hashing while preserving exact SHA-256 checks).
pub fn stream_sha_only(
    input: &mut dyn Read,
    size: u64,
    out: &mut dyn Write,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    Ok(stream_internal(
        input,
        size,
        out,
        false,
        false,
        max_bytes_per_sec,
        progress,
        cancel,
    )?
    .sha)
}

#[allow(clippy::too_many_arguments)]
fn stream_internal(
    input: &mut dyn Read,
    size: u64,
    out: &mut dyn Write,
    capture: bool,
    compute_blake: bool,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<Content> {
    let mut sha = Sha256::new();
    let mut blake = compute_blake.then(blake3::Hasher::new);
    let mut json = Vec::new();
    let mut prefix = Vec::with_capacity(32);
    let mut copied = 0;
    let buf_len = if size == 0 {
        4096
    } else {
        usize::try_from(size.min(IO_BUF_BYTES as u64)).unwrap_or(IO_BUF_BYTES)
    };
    let mut buf = vec![0u8; buf_len.max(4096)];
    let started = Instant::now();
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            bail!("operation cancelled by user");
        }
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        ensure!(copied <= size, "member exceeds declared size");
        let chunk = &buf[..n];
        if prefix.len() < 32 {
            prefix.extend_from_slice(&chunk[..(32 - prefix.len()).min(n)]);
        }
        sha.update(chunk);
        if let Some(ref mut b) = blake {
            b.update(chunk);
        }
        out.write_all(chunk)?;
        if let Some(p) = progress {
            p.inc_bytes(n as u64);
        }
        if capture && size <= 1024 * 1024 {
            json.extend_from_slice(chunk);
        }
        if let Some(rate) = max_bytes_per_sec
            && rate > 0
        {
            let expected = Duration::from_secs_f64(copied as f64 / rate as f64);
            let elapsed = started.elapsed();
            if expected > elapsed {
                thread::sleep(expected - elapsed);
            }
        }
    }
    ensure!(
        copied == size,
        "incomplete entry ({copied} of {size} bytes)"
    );
    Ok(Content {
        sha: format!("{:x}", sha.finalize()),
        blake: blake
            .map(|b| b.finalize().to_hex().to_string())
            .unwrap_or_default(),
        json,
        prefix,
    })
}
