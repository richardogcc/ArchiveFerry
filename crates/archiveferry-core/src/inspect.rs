//! Media classification and optional bounded FFprobe stream inspection.

use crate::{
    contracts::{MediaInspection, MediaInspector},
    db, jpeg, lock, metadata, paths,
    transfer::Target,
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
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

/// Inspect migrated media files in a job using magic-byte checks, Motion Photo trailer detection,
/// Live Photo photo+video pairing, and optional bounded `ffprobe` stream inspection.
pub fn inspect_job(job: &Path, media_filter: Option<i64>) -> Result<Value> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;
    let inspector = BuiltinMediaInspector;

    let mut rows_data: Vec<(i64, String, String, String, i64)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id,kind,path,output,size FROM entries WHERE kind IN ('photo','video') AND output IS NOT NULL ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            rows_data.push((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
        }
    }

    // Index Live Photo pairs: same parent dir + same normalized stem with one photo and one video.
    let mut photos_by_stem: HashMap<(String, String), Vec<i64>> = HashMap::new();
    let mut videos_by_stem: HashMap<(String, String), Vec<i64>> = HashMap::new();
    for (id, kind, src_path, _, _) in &rows_data {
        let (dir, base) = src_path.rsplit_once('/').unwrap_or(("", src_path.as_str()));
        let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
        let key = (
            metadata::normalize_nfc(dir),
            metadata::normalize_nfc(stem).to_lowercase(),
        );
        if kind == "photo" {
            photos_by_stem.entry(key).or_default().push(*id);
        } else {
            videos_by_stem.entry(key).or_default().push(*id);
        }
    }
    let mut live_pairs: HashMap<i64, i64> = HashMap::new();
    for (key, p_ids) in &photos_by_stem {
        if p_ids.len() == 1
            && let Some(v_ids) = videos_by_stem.get(key)
            && v_ids.len() == 1
        {
            live_pairs.insert(p_ids[0], v_ids[0]);
            live_pairs.insert(v_ids[0], p_ids[0]);
        }
    }

    let mut inspected = Vec::new();
    let mut ffprobe_available = false;
    let mut stream_errors = 0usize;

    for (id, kind, src_path, output, size) in rows_data {
        if media_filter.is_some() && media_filter != Some(id) {
            continue;
        }
        let path = paths::output(&target.root, &output, false)?;
        let mut motion_trailer_offset: Option<usize> = None;
        if kind == "photo" && size > 0 && size <= (32 << 20) && path.is_file() {
            let ext = output
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .unwrap_or_default();
            if (ext == "jpg" || ext == "jpeg")
                && let Ok(bytes) = fs::read(&path)
            {
                motion_trailer_offset = jpeg::trailing_payload_offset(&bytes);
            }
        }

        let (verification_level, probe_summary, probe_error) = if !path.is_file() {
            (
                "missing",
                Value::Null,
                Some("output file missing".to_owned()),
            )
        } else if size == 0 {
            (
                "zero-byte",
                Value::Null,
                Some("zero-byte media file".to_owned()),
            )
        } else {
            match inspector.probe_file(&path) {
                Ok(Some(v)) => {
                    ffprobe_available = true;
                    let streams = v["streams"].as_array().map(|a| {
                        a.iter()
                            .map(|s| {
                                json!({
                                    "codec_type": s.get("codec_type"),
                                    "codec_name": s.get("codec_name"),
                                    "width": s.get("width"),
                                    "height": s.get("height"),
                                    "duration": s.get("duration")
                                })
                            })
                            .collect::<Vec<_>>()
                    });
                    (
                        "ffprobe-streams",
                        json!({ "streams": streams, "format_name": v["format"]["format_name"], "duration": v["format"]["duration"] }),
                        None,
                    )
                }
                Ok(None) => ("binary-only-no-ffprobe", Value::Null, None),
                Err(e) => {
                    ffprobe_available = true;
                    stream_errors += 1;
                    ("ffprobe-error", Value::Null, Some(format!("{e:#}")))
                }
            }
        };

        inspected.push(json!({
            "media_id": id,
            "kind": kind,
            "path": src_path,
            "output": output,
            "bytes": size,
            "live_photo_pair_id": live_pairs.get(&id),
            "is_motion_photo": motion_trailer_offset.is_some(),
            "motion_trailer_offset": motion_trailer_offset,
            "verification_level": verification_level,
            "probe": probe_summary,
            "error": probe_error
        }));
    }

    Ok(json!({
        "ffprobe_available": ffprobe_available,
        "live_photo_pairs_detected": live_pairs.len() / 2,
        "stream_errors": stream_errors,
        "inspected": inspected
    }))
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
