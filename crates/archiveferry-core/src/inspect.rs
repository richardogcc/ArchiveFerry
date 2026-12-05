//! Media classification and optional bounded FFprobe stream inspection.

use crate::{
    contracts::{MediaInspection, MediaInspector},
    metadata,
};
use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_PROBE_BYTES: u64 = 256 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

pub struct BuiltinMediaInspector;

impl MediaInspector for BuiltinMediaInspector {
    fn classify(&self, path: &str, prefix: &[u8], size: u64) -> MediaInspection {
        let by_ext = metadata::category(path);
        match metadata::signature(prefix) {
            Some(by_sig) => MediaInspection {
                category: by_sig,
                detected_by_signature: true,
                zero_byte: size == 0,
                probe_streams: None,
            },
            None => MediaInspection {
                category: by_ext,
                detected_by_signature: false,
                zero_byte: size == 0,
                probe_streams: None,
            },
        }
    }

    fn probe_file(&self, path: &Path) -> Result<Option<Value>> {
        let abs = std::path::absolute(path)?;
        let mut out = tempfile::tempfile()?;
        let err = tempfile::tempfile()?;
        let spawn = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(abs.as_os_str())
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(err.try_clone()?)
            .spawn();

        let mut child = match spawn {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };

        let start = Instant::now();
        loop {
            if start.elapsed() > PROBE_TIMEOUT
                || out.metadata()?.len() > MAX_PROBE_BYTES
                || err.metadata()?.len() > 65536
            {
                let _ = child.kill();
                let _ = child.wait();
                bail!("ffprobe exceeded time or output limit");
            }
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "ffprobe reported an unreadable stream");
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }

        out.seek(SeekFrom::Start(0))?;
        let mut buf = Vec::new();
        out.take(MAX_PROBE_BYTES + 1).read_to_end(&mut buf)?;
        ensure!(
            buf.len() as u64 <= MAX_PROBE_BYTES,
            "ffprobe output truncated"
        );
        let parsed: Value = serde_json::from_slice(&buf)?;
        Ok(Some(parsed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_detects_zero_byte_and_signatures() {
        let inspector = BuiltinMediaInspector;
        let zero = inspector.classify("photo.jpg", b"", 0);
        assert_eq!(zero.category, "photo");
        assert!(zero.zero_byte);
        assert!(!zero.detected_by_signature);

        let png_as_jpg = inspector.classify("renamed.jpg", b"\x89PNG\r\n\x1a\n1234", 12);
        assert_eq!(png_as_jpg.category, "photo");
        assert!(png_as_jpg.detected_by_signature);
        assert!(!png_as_jpg.zero_byte);
    }
}
