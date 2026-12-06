use crate::{
    db,
    exiftool::ExifToolSession,
    jpeg, lock, paths,
    transfer::{Target, check_file, publish},
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_JPEG: u64 = 32 << 20;

fn parse_exiftool_major(version: &str) -> Option<u32> {
    version.trim().split('.').next()?.parse().ok()
}

fn exiftool(args: &[&OsStr]) -> Result<Vec<u8>> {
    let mut out = tempfile::tempfile()?;
    let err = tempfile::tempfile()?;
    let mut child = Command::new("exiftool")
        .args(["-config", ""])
        .args(args)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn()
        .context("ExifTool 12.x+ is required for JPEG date restoration")?;
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(30)
            || out.metadata()?.len() > 65536
            || err.metadata()?.len() > 65536
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("ExifTool exceeded time or output limit")
        }
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success() && err.metadata()?.len() == 0,
                "ExifTool failed or issued a warning; original preserved"
            );
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    out.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    out.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "ExifTool output exceeded limit");
    Ok(bytes)
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && m.len() <= limit,
        "JPEG outside regular-file size limit"
    );
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "JPEG changed while reading");
    Ok(data)
}

fn ensure_schema_v3(job: &Path, conn: &mut Connection) -> Result<()> {
    if has_derivatives(conn)? {
        return Ok(());
    }
    let snapshot = tempfile::Builder::new()
        .prefix("before-v3-")
        .suffix(".sqlite")
        .tempfile_in(job)?;
    let name = std::path::absolute(snapshot.path())?;
    conn.execute(
        "VACUUM INTO ?",
        [name.to_str().context("invalid backup path")?],
    )?;
    snapshot.as_file().sync_all()?;
    let backup = Connection::open_with_flags(&name, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ensure!(
        backup.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "schema backup integrity check failed"
    );
    drop(backup);
    snapshot.keep()?;
    fs::File::open(job)?.sync_all()?;
    let tx = conn.transaction()?;
    tx.execute_batch("CREATE TABLE restorations(media INTEGER NOT NULL,sidecar INTEGER NOT NULL,output TEXT NOT NULL,source_sha TEXT NOT NULL,sha TEXT NOT NULL,size INTEGER NOT NULL,date TEXT NOT NULL,tool TEXT NOT NULL,verified INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(media,sidecar,output)); PRAGMA user_version=3;")?;
    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('schema-backup',?)",
        [name.file_name().and_then(OsStr::to_str)],
    )?;
    tx.commit()?;
    Ok(())
}

/// Restore one explicitly selected logical asset onto a separate derivative.
pub fn restore_date(job: &Path, media: i64) -> Result<Value> {
    let _guard = lock(job)?;
    let mut conn = db(job)?;
    let target = Target::open(&conn)?;
    let _destination_guard = target.lock_files(true)?;
    let (path,sha,size,sidecar,evidence,evidence_size,evidence_sha,date):(String,String,i64,i64,String,i64,String,String)=
        conn.query_row("SELECT m.output,m.sha,m.size,s.id,s.output,s.size,s.sha,strftime('%Y:%m:%d %H:%M:%S',s.captured,'unixepoch')
            FROM entries m JOIN entries s ON s.media_id=m.id WHERE m.id=? AND m.kind='photo' AND s.captured IS NOT NULL AND m.state='verified' AND s.state='verified'",[media],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?))).context("select a verified photo with a resolved capture instant")?;
    check_file(
        &paths::output(&target.root, &evidence, false)?,
        evidence_size.try_into()?,
        &evidence_sha,
    )?;
    let size_u64 = u64::try_from(size)?;
    ensure!(
        size_u64 <= MAX_JPEG,
        "JPEG exceeds 32 MiB restoration limit"
    );
    let input = read_limited(&paths::output(&target.root, &path, false)?, MAX_JPEG)?;
    ensure!(
        format!("{:x}", Sha256::digest(&input)) == sha,
        "verified original has changed"
    );
    jpeg::exif_segment(&input, false)?;
    let version = String::from_utf8(exiftool(&[OsStr::new("-ver")])?)?;
    ensure!(
        parse_exiftool_major(&version).is_some_and(|major| major >= 12),
        "restoration requires ExifTool 12.x or newer (found {})",
        version.trim()
    );
    let staging = tempfile::tempdir_in(job)?;
    let copy = std::path::absolute(staging.path().join("work.jpg"))?;
    fs::write(&copy, &input)?;
    let time_tag = format!("-ExifIFD:DateTimeOriginal={date}");
    exiftool(&[
        "-overwrite_original".as_ref(),
        time_tag.as_ref(),
        "-ExifIFD:OffsetTimeOriginal=+00:00".as_ref(),
        copy.as_os_str(),
    ])?;
    let result = read_limited(&copy, MAX_JPEG + 65536)?;
    let exif = jpeg::exif_segment(&result, true)?.context("missing EXIF segment")?;
    ensure!(
        result[..exif.start] == input[..exif.start.min(input.len())]
            && input.get(exif.start..) == Some(&result[exif.end..]),
        "bytes outside the added EXIF segment changed"
    );
    let tags: Value = serde_json::from_slice(&exiftool(&[
        "-j".as_ref(),
        "-G1".as_ref(),
        "-ExifIFD:DateTimeOriginal".as_ref(),
        "-ExifIFD:OffsetTimeOriginal".as_ref(),
        copy.as_os_str(),
    ])?)?;
    ensure!(
        tags[0]["ExifIFD:DateTimeOriginal"] == date
            && tags[0]["ExifIFD:OffsetTimeOriginal"] == "+00:00",
        "EXIF readback mismatch"
    );
    let processed = format!("{:x}", Sha256::digest(&result));
    let out = format!("Derivatives/{processed}.jpg");
    let bytes = result.len() as i64;
    ensure_schema_v3(job, &mut conn)?;

    conn.execute("INSERT OR IGNORE INTO restorations(media,sidecar,output,source_sha,sha,size,date,tool) VALUES(?,?,?,?,?,?,?,?)",params![media,sidecar,out,sha,processed,bytes,date,version.trim()])?;
    conn.execute(
        "UPDATE restorations SET verified=0 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    if let Err(e) = publish(
        &conn,
        &target,
        &out,
        &mut result.as_slice(),
        bytes as u64,
        &processed,
    ) {
        conn.execute(
            "INSERT INTO events(operation,detail) VALUES('restore-error',?)",
            [format!("media {media}: {e:#}")],
        )?;
        return Err(e);
    }
    target.record_sync(&conn)?;
    conn.execute(
        "UPDATE restorations SET verified=1 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    conn.execute("INSERT INTO events(operation,detail) VALUES('restore-date',?)",[json!({"media":media,"sidecar":sidecar,"original":sha,"derived":processed,"utc":date,"output":out}).to_string()])?;
    Ok(
        json!({"media_id":media,"sidecar_id":sidecar,"original_sha256":sha,"processed_sha256":processed,"verified_destination_sha256":processed,"output":out,"capture_utc":date,"offset":"+00:00","exiftool":version.trim()}),
    )
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => (),
            c => out.push(c),
        }
    }
    out
}

/// Generate a normalized, XML-escaped XMP sidecar for ANY verified photo or video
/// (including RAW, HEIC, Motion Photos and videos where embedded writes are unsafe).
pub fn export_xmp(job: &Path, media: i64) -> Result<Value> {
    let _guard = lock(job)?;
    let mut conn = db(job)?;
    let target = Target::open(&conn)?;
    let _destination_guard = target.lock_files(true)?;
    let (media_output, sha, sidecar, evidence, evidence_size, evidence_sha, iso_utc): (
        String,
        String,
        i64,
        String,
        i64,
        String,
        Option<String>,
    ) = conn
        .query_row(
            "SELECT m.output,m.sha,s.id,s.output,s.size,s.sha,
                    CASE WHEN s.captured IS NOT NULL THEN strftime('%Y-%m-%dT%H:%M:%SZ',s.captured,'unixepoch') END
             FROM entries m JOIN entries s ON s.media_id=m.id
             WHERE m.id=? AND m.kind IN ('photo','video') AND m.state='verified' AND s.state='verified'",
            [media],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .context("select a verified photo or video with a resolved sidecar")?;

    let evidence_path = paths::output(&target.root, &evidence, false)?;
    check_file(&evidence_path, evidence_size.try_into()?, &evidence_sha)?;
    let raw_json = read_limited(&evidence_path, 1024 * 1024)?;
    let v: Value = serde_json::from_slice(&raw_json)?;

    let title = v["title"].as_str().unwrap_or("");
    let description = v["description"].as_str().unwrap_or("");
    let favorite = v["favorited"].as_bool().unwrap_or(false);

    let mut xmp = String::new();
    xmp.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    xmp.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
    xmp.push_str("  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    xmp.push_str("    <rdf:Description rdf:about=\"\"\n");
    xmp.push_str("      xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n");
    xmp.push_str("      xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n");
    xmp.push_str("      xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\">\n");
    if let Some(ref ts) = iso_utc {
        xmp.push_str(&format!(
            "      <photoshop:DateCreated>{}</photoshop:DateCreated>\n",
            xml_escape(ts)
        ));
    }
    if !title.is_empty() {
        xmp.push_str(&format!(
            "      <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n",
            xml_escape(title)
        ));
    }
    if !description.is_empty() {
        xmp.push_str(&format!(
            "      <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:description>\n",
            xml_escape(description)
        ));
    }
    if favorite {
        xmp.push_str("      <xmp:Rating>5</xmp:Rating>\n");
    }
    xmp.push_str("    </rdf:Description>\n");
    xmp.push_str("  </rdf:RDF>\n");
    xmp.push_str("</x:xmpmeta>\n");
    xmp.push_str("<?xpacket end=\"w\"?>\n");

    let xmp_bytes = xmp.into_bytes();
    let xmp_sha = format!("{:x}", Sha256::digest(&xmp_bytes));
    let out = format!("Sidecars/{media}-{}.xmp", &xmp_sha[..16]);
    let byte_len = xmp_bytes.len() as i64;
    let date_val = iso_utc.as_deref().unwrap_or("unknown");

    ensure_schema_v3(job, &mut conn)?;
    conn.execute(
        "INSERT OR IGNORE INTO restorations(media,sidecar,output,source_sha,sha,size,date,tool) VALUES(?,?,?,?,?,?,?,?)",
        params![media, sidecar, out, sha, xmp_sha, byte_len, date_val, "archiveferry-xmp-v1"],
    )?;
    conn.execute(
        "UPDATE restorations SET verified=0 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    publish(
        &conn,
        &target,
        &out,
        &mut xmp_bytes.as_slice(),
        byte_len as u64,
        &xmp_sha,
    )?;
    target.record_sync(&conn)?;
    conn.execute(
        "UPDATE restorations SET verified=1 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    conn.execute(
        "INSERT INTO events(operation,detail) VALUES('export-xmp',?)",
        [json!({"media":media,"sidecar":sidecar,"media_output":media_output,"xmp_output":out,"sha256":xmp_sha}).to_string()],
    )?;
    Ok(json!({
        "media_id": media,
        "sidecar_id": sidecar,
        "media_output": media_output,
        "xmp_output": out,
        "xmp_sha256": xmp_sha,
        "capture_utc": iso_utc,
        "favorite": favorite,
    }))
}

fn is_raw_or_unsafe_embed_ext(ext: &str) -> bool {
    matches!(
        ext,
        "dng"
            | "nef"
            | "cr2"
            | "cr3"
            | "arw"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "bmp"
            | "gif"
    )
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "mov" | "m4v" | "3gp")
}

fn is_safe_embed_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "webp" | "tif" | "tiff" | "heic" | "heif" | "avif"
    )
}

fn json_nonzero_gps(gps: &Value) -> Option<(f64, f64, Option<f64>)> {
    let lat = gps.get("latitude")?.as_f64()?;
    let lon = gps.get("longitude")?.as_f64()?;
    // Explicitly reject provider zero sentinel (0.0, 0.0) without separate corroboration.
    if lat.abs() < 1e-9 && lon.abs() < 1e-9 {
        return None;
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let alt = gps.get("altitude").and_then(Value::as_f64);
    Some((lat, lon, alt))
}

fn sanitize_tag_value(raw: &str) -> String {
    raw.chars()
        .filter(|&c| !c.is_control() || c == ' ')
        .take(2048)
        .collect()
}

/// Restore missing EXIF, IPTC, XMP and QuickTime metadata across one or all verified media items
/// using a single persistent ExifTool `-stay_open` session.
///
/// Policy:
/// - Originals are never modified; derivatives are written under `Derivatives/` and verified.
/// - Valid existing embedded metadata is preserved unless `overwrite_existing` is true.
/// - RAW formats, unsupported containers and Motion Photos (trailing payload detected)
///   automatically receive normalized XMP sidecars under `Sidecars/` instead of embedded writes.
pub fn restore_batch(job: &Path, media_ids: &[i64], overwrite_existing: bool) -> Result<Value> {
    restore_batch_with_progress(job, media_ids, overwrite_existing, None, None)
}

/// Progress- and cancellation-aware variant of `restore_batch` for Desktop/Web UIs.
pub fn restore_batch_with_progress(
    job: &Path,
    media_ids: &[i64],
    overwrite_existing: bool,
    progress: Option<&crate::progress::ProgressTracker>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Value> {
    let _guard = lock(job)?;
    let mut conn = db(job)?;
    let target = Target::open(&conn)?;
    let _destination_guard = target.lock_files(true)?;

    struct Candidate {
        media_id: i64,
        kind: String,
        output: String,
        sha: String,
        size: i64,
        sidecar_id: i64,
        evidence_output: String,
        evidence_size: i64,
        evidence_sha: String,
        exif_date: Option<String>,
        iso_date: Option<String>,
    }

    let mut candidates = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT m.id,m.kind,m.output,m.sha,m.size,s.id,s.output,s.size,s.sha,
                    CASE WHEN s.captured IS NOT NULL THEN strftime('%Y:%m:%d %H:%M:%S',s.captured,'unixepoch') END,
                    CASE WHEN s.captured IS NOT NULL THEN strftime('%Y-%m-%dT%H:%M:%SZ',s.captured,'unixepoch') END
             FROM entries m JOIN entries s ON s.media_id=m.id
             WHERE m.kind IN ('photo','video') AND m.state='verified' AND s.state='verified'
             ORDER BY m.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if !media_ids.is_empty() && !media_ids.contains(&id) {
                continue;
            }
            candidates.push(Candidate {
                media_id: id,
                kind: r.get(1)?,
                output: r.get(2)?,
                sha: r.get(3)?,
                size: r.get(4)?,
                sidecar_id: r.get(5)?,
                evidence_output: r.get(6)?,
                evidence_size: r.get(7)?,
                evidence_sha: r.get(8)?,
                exif_date: r.get(9)?,
                iso_date: r.get(10)?,
            });
        }
    }

    if candidates.is_empty() {
        return Ok(json!({
            "restored_embedded": 0,
            "exported_xmp_fallback": 0,
            "skipped_up_to_date": 0,
            "errors": 0,
            "results": []
        }));
    }

    ensure_schema_v3(job, &mut conn)?;
    let total_candidates = candidates.len() as u64;
    let total_bytes: u64 = candidates
        .iter()
        .map(|c| u64::try_from(c.size).unwrap_or(0))
        .sum();
    if let Some(p) = progress {
        p.reset_done();
        p.set_totals(total_candidates, total_bytes);
        p.set_phase("restoring-metadata");
        p.log(format!(
            "Restoring metadata for {total_candidates} verified media file(s)..."
        ));
    }
    let mut session: Option<ExifToolSession> = None;
    let mut restored_embedded = 0usize;
    let mut exported_xmp_fallback = 0usize;
    let mut skipped_up_to_date = 0usize;
    let mut errors = 0usize;
    let mut results = Vec::new();

    for c in candidates {
        if cancel.is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed)) {
            bail!("metadata restore cancelled by user");
        }
        if let Some(p) = progress {
            p.set_current(&c.output);
        }
        let size_track = u64::try_from(c.size).unwrap_or(0);
        let evidence_path = paths::output(&target.root, &c.evidence_output, false)?;
        check_file(&evidence_path, c.evidence_size.try_into()?, &c.evidence_sha)?;
        let raw_json = read_limited(&evidence_path, 1024 * 1024)?;
        let meta: Value = serde_json::from_slice(&raw_json)?;

        let ext = c
            .output
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();

        let src_path = paths::output(&target.root, &c.output, false)?;
        let size_u64 = u64::try_from(c.size)?;
        let mut motion_trailer = false;
        if (ext == "jpg" || ext == "jpeg") && size_u64 <= MAX_JPEG {
            let bytes = read_limited(&src_path, MAX_JPEG)?;
            if jpeg::trailing_payload_offset(&bytes).is_some() {
                motion_trailer = true;
            }
        }

        let can_embed = !motion_trailer
            && !is_raw_or_unsafe_embed_ext(&ext)
            && (is_safe_embed_image_ext(&ext) || is_video_ext(&ext))
            && size_u64 <= (256 << 20);

        if !can_embed {
            let xmp = write_xmp_internal(
                &conn,
                &target,
                XmpRequest {
                    media: c.media_id,
                    media_output: &c.output,
                    sha: &c.sha,
                    sidecar: c.sidecar_id,
                    meta: &meta,
                    iso_utc: c.iso_date.as_deref(),
                },
            )?;
            exported_xmp_fallback += 1;
            if let Some(p) = progress {
                let n = p.inc_files(1);
                p.inc_bytes(size_track);
                if n.is_multiple_of(100) {
                    p.log(format!("Processed {n}/{total_candidates} media items"));
                }
            }
            results.push(json!({
                "media_id": c.media_id,
                "mode": "xmp-sidecar",
                "reason": if motion_trailer { "motion-photo-preserved" } else { "format-sidecar-policy" },
                "detail": xmp
            }));
            continue;
        }

        if session.is_none() {
            session = Some(ExifToolSession::start()?);
        }
        let et = session.as_mut().expect("session started");

        let staging = tempfile::tempdir_in(job)?;
        let work_file = staging.path().join(format!("work.{ext}"));
        fs::copy(&src_path, &work_file)?;
        check_file(&work_file, size_u64, &c.sha)?;

        let read_list = [
            "-ExifIFD:DateTimeOriginal",
            "-QuickTime:CreateDate",
            "-EXIF:GPSLatitude",
            "-EXIF:GPSLongitude",
            "-XMP-dc:Description",
            "-EXIF:ImageDescription",
            "-XMP-dc:Title",
            "-XMP-xmp:Rating",
        ];
        let before = et.read_tags(&work_file, &read_list)?;
        let before_obj = &before[0];

        let mut assignments: Vec<String> = Vec::new();
        let mut verify_tags: Vec<(&str, String)> = Vec::new();

        // 1. Capture date
        if let Some(ref exif_dt) = c.exif_date {
            if c.kind == "video" || is_video_ext(&ext) {
                let has_qt = before_obj
                    .get("QuickTime:CreateDate")
                    .is_some_and(|v| !v.is_null());
                if overwrite_existing || !has_qt {
                    assignments.push(format!("-QuickTime:CreateDate={exif_dt}"));
                    verify_tags.push(("QuickTime:CreateDate", exif_dt.clone()));
                    if let Some(ref iso) = c.iso_date {
                        assignments.push(format!("-Keys:CreationDate={iso}"));
                    }
                }
            } else {
                let has_dt = before_obj
                    .get("ExifIFD:DateTimeOriginal")
                    .is_some_and(|v| !v.is_null());
                if overwrite_existing || !has_dt {
                    assignments.push(format!("-ExifIFD:DateTimeOriginal={exif_dt}"));
                    assignments.push("-ExifIFD:OffsetTimeOriginal=+00:00".to_owned());
                    verify_tags.push(("ExifIFD:DateTimeOriginal", exif_dt.clone()));
                }
            }
        }

        // 2. Non-zero GPS (prefer geoDataExif when non-zero, else geoData)
        let has_gps = before_obj
            .get("EXIF:GPSLatitude")
            .is_some_and(|v| !v.is_null())
            && before_obj
                .get("EXIF:GPSLongitude")
                .is_some_and(|v| !v.is_null());
        if (overwrite_existing || !has_gps)
            && !is_video_ext(&ext)
            && let Some((lat, lon, alt)) = json_nonzero_gps(&meta["geoDataExif"])
                .or_else(|| json_nonzero_gps(&meta["geoData"]))
        {
            assignments.push(format!("-EXIF:GPSLatitude={}", lat.abs()));
            assignments.push(format!(
                "-EXIF:GPSLatitudeRef={}",
                if lat >= 0.0 { "N" } else { "S" }
            ));
            assignments.push(format!("-EXIF:GPSLongitude={}", lon.abs()));
            assignments.push(format!(
                "-EXIF:GPSLongitudeRef={}",
                if lon >= 0.0 { "E" } else { "W" }
            ));
            if let Some(a) = alt
                && a.abs() > 1e-6
            {
                assignments.push(format!("-EXIF:GPSAltitude={}", a.abs()));
                assignments.push(format!(
                    "-EXIF:GPSAltitudeRef={}",
                    if a >= 0.0 { "0" } else { "1" }
                ));
            }
        }

        // 3. Description / Title / Favorite
        let has_desc = before_obj
            .get("XMP-dc:Description")
            .is_some_and(|v| !v.is_null())
            || before_obj
                .get("EXIF:ImageDescription")
                .is_some_and(|v| !v.is_null());
        if let Some(desc) = meta["description"].as_str().filter(|s| !s.is_empty())
            && (overwrite_existing || !has_desc)
        {
            let clean = sanitize_tag_value(desc);
            assignments.push(format!("-XMP-dc:Description={clean}"));
            if !is_video_ext(&ext) {
                assignments.push(format!("-EXIF:ImageDescription={clean}"));
                assignments.push(format!("-IPTC:Caption-Abstract={clean}"));
            }
            verify_tags.push(("XMP-dc:Description", clean));
        }

        let has_title = before_obj.get("XMP-dc:Title").is_some_and(|v| !v.is_null());
        if let Some(title) = meta["title"].as_str().filter(|s| !s.is_empty())
            && (overwrite_existing || !has_title)
        {
            let clean = sanitize_tag_value(title);
            assignments.push(format!("-XMP-dc:Title={clean}"));
        }

        let has_rating = before_obj
            .get("XMP-xmp:Rating")
            .is_some_and(|v| !v.is_null());
        if meta["favorited"].as_bool() == Some(true) && (overwrite_existing || !has_rating) {
            assignments.push("-XMP-xmp:Rating=5".to_owned());
        }

        if assignments.is_empty() {
            skipped_up_to_date += 1;
            if let Some(p) = progress {
                p.inc_files(1);
                p.inc_bytes(size_track);
            }
            results.push(json!({
                "media_id": c.media_id,
                "mode": "skipped-already-present"
            }));
            continue;
        }

        if let Err(err) = et.write_tags(&work_file, &assignments) {
            errors += 1;
            if let Some(p) = progress {
                p.inc_files(1);
                p.inc_bytes(size_track);
                p.log(format!("Error restoring {}: {err:#}", c.output));
            }
            conn.execute(
                "INSERT INTO events(operation,detail) VALUES('restore-error',?)",
                [format!("media {}: {err:#}", c.media_id)],
            )?;
            results.push(json!({
                "media_id": c.media_id,
                "mode": "error",
                "error": format!("{err:#}")
            }));
            continue;
        }

        // Independent readback verification via persistent ExifTool
        let after = et.read_tags(&work_file, &read_list)?;
        let after_obj = &after[0];
        let mut readback_ok = true;
        for (tag_key, expected_val) in &verify_tags {
            if after_obj.get(*tag_key).and_then(Value::as_str) != Some(expected_val.as_str()) {
                readback_ok = false;
                break;
            }
        }
        if !readback_ok {
            errors += 1;
            if let Some(p) = progress {
                p.inc_files(1);
                p.inc_bytes(size_track);
            }
            conn.execute(
                "INSERT INTO events(operation,detail) VALUES('restore-error',?)",
                [format!("media {}: ExifTool readback mismatch", c.media_id)],
            )?;
            results.push(json!({
                "media_id": c.media_id,
                "mode": "error",
                "error": "ExifTool readback mismatch"
            }));
            continue;
        }

        let derived_meta = fs::metadata(&work_file)?;
        let derived_size = derived_meta.len();
        let mut hasher = Sha256::new();
        let mut f = fs::File::open(&work_file)?;
        std::io::copy(&mut f, &mut hasher)?;
        let derived_sha = format!("{:x}", hasher.finalize());
        let out_rel = format!("Derivatives/{derived_sha}.{ext}");
        let date_col = c.exif_date.as_deref().unwrap_or("unknown");

        conn.execute(
            "INSERT OR IGNORE INTO restorations(media,sidecar,output,source_sha,sha,size,date,tool) VALUES(?,?,?,?,?,?,?,?)",
            params![
                c.media_id,
                c.sidecar_id,
                out_rel,
                c.sha,
                derived_sha,
                i64::try_from(derived_size)?,
                date_col,
                format!("exiftool-batch-{}", et.version())
            ],
        )?;
        conn.execute(
            "UPDATE restorations SET verified=0 WHERE media=? AND sidecar=? AND output=?",
            params![c.media_id, c.sidecar_id, out_rel],
        )?;
        let mut reader = fs::File::open(&work_file)?;
        publish(
            &conn,
            &target,
            &out_rel,
            &mut reader,
            derived_size,
            &derived_sha,
        )?;
        target.record_sync(&conn)?;
        conn.execute(
            "UPDATE restorations SET verified=1 WHERE media=? AND sidecar=? AND output=?",
            params![c.media_id, c.sidecar_id, out_rel],
        )?;
        conn.execute(
            "INSERT INTO events(operation,detail) VALUES('restore-metadata',?)",
            [json!({
                "media": c.media_id,
                "sidecar": c.sidecar_id,
                "original_sha256": c.sha,
                "derived_sha256": derived_sha,
                "output": out_rel,
                "before": before_obj,
                "after": after_obj,
                "tool": et.version()
            })
            .to_string()],
        )?;
        restored_embedded += 1;
        if let Some(p) = progress {
            let n = p.inc_files(1);
            p.inc_bytes(size_track);
            if n.is_multiple_of(100) {
                p.log(format!("Restored {n}/{total_candidates} media items"));
            }
        }
        results.push(json!({
            "media_id": c.media_id,
            "mode": "embedded-derivative",
            "output": out_rel,
            "original_sha256": c.sha,
            "derived_sha256": derived_sha,
            "tags_written": assignments.len()
        }));
    }

    Ok(json!({
        "restored_embedded": restored_embedded,
        "exported_xmp_fallback": exported_xmp_fallback,
        "skipped_up_to_date": skipped_up_to_date,
        "errors": errors,
        "results": results
    }))
}

struct XmpRequest<'a> {
    media: i64,
    media_output: &'a str,
    sha: &'a str,
    sidecar: i64,
    meta: &'a Value,
    iso_utc: Option<&'a str>,
}

fn write_xmp_internal(conn: &Connection, target: &Target, req: XmpRequest<'_>) -> Result<Value> {
    let media = req.media;
    let media_output = req.media_output;
    let sha = req.sha;
    let sidecar = req.sidecar;
    let v = req.meta;
    let iso_utc = req.iso_utc;
    let title = v["title"].as_str().unwrap_or("");
    let description = v["description"].as_str().unwrap_or("");
    let favorite = v["favorited"].as_bool().unwrap_or(false);

    let mut xmp = String::new();
    xmp.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    xmp.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
    xmp.push_str("  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    xmp.push_str("    <rdf:Description rdf:about=\"\"\n");
    xmp.push_str("      xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n");
    xmp.push_str("      xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n");
    xmp.push_str("      xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\">\n");
    if let Some(ts) = iso_utc {
        xmp.push_str(&format!(
            "      <photoshop:DateCreated>{}</photoshop:DateCreated>\n",
            xml_escape(ts)
        ));
    }
    if !title.is_empty() {
        xmp.push_str(&format!(
            "      <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n",
            xml_escape(title)
        ));
    }
    if !description.is_empty() {
        xmp.push_str(&format!(
            "      <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:description>\n",
            xml_escape(description)
        ));
    }
    if favorite {
        xmp.push_str("      <xmp:Rating>5</xmp:Rating>\n");
    }
    xmp.push_str("    </rdf:Description>\n");
    xmp.push_str("  </rdf:RDF>\n");
    xmp.push_str("</x:xmpmeta>\n");
    xmp.push_str("<?xpacket end=\"w\"?>\n");

    let xmp_bytes = xmp.into_bytes();
    let xmp_sha = format!("{:x}", Sha256::digest(&xmp_bytes));
    let out = format!("Sidecars/{media}-{}.xmp", &xmp_sha[..16]);
    let byte_len = xmp_bytes.len() as i64;
    let date_val = iso_utc.unwrap_or("unknown");

    conn.execute(
        "INSERT OR IGNORE INTO restorations(media,sidecar,output,source_sha,sha,size,date,tool) VALUES(?,?,?,?,?,?,?,?)",
        params![media, sidecar, out, sha, xmp_sha, byte_len, date_val, "archiveferry-xmp-v1"],
    )?;
    conn.execute(
        "UPDATE restorations SET verified=0 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    publish(
        conn,
        target,
        &out,
        &mut xmp_bytes.as_slice(),
        byte_len as u64,
        &xmp_sha,
    )?;
    target.record_sync(conn)?;
    conn.execute(
        "UPDATE restorations SET verified=1 WHERE media=? AND sidecar=? AND output=?",
        params![media, sidecar, out],
    )?;
    conn.execute(
        "INSERT INTO events(operation,detail) VALUES('export-xmp',?)",
        [json!({"media":media,"sidecar":sidecar,"media_output":media_output,"xmp_output":out,"sha256":xmp_sha}).to_string()],
    )?;
    Ok(json!({
        "media_id": media,
        "sidecar_id": sidecar,
        "media_output": media_output,
        "xmp_output": out,
        "xmp_sha256": xmp_sha,
        "capture_utc": iso_utc,
        "favorite": favorite,
    }))
}

pub(crate) fn has_derivatives(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='restorations' AND type='table')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn verify_derivatives(conn: &Connection, target: &Target) -> Result<usize> {
    if !has_derivatives(conn)? {
        return Ok(0);
    }
    let mut query = conn.prepare("SELECT media,output,size,sha FROM restorations")?;
    let mut rows = query.query([])?;
    let mut failures = 0;
    while let Some(r) = rows.next()? {
        target.check()?;
        let id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        let size = u64::try_from(r.get::<_, i64>(2)?)?;
        let sha: String = r.get(3)?;
        let ok = paths::output(&target.root, &name, false)
            .and_then(|p| check_file(&p, size, &sha))
            .is_ok();
        conn.execute(
            "UPDATE restorations SET verified=? WHERE media=? AND output=?",
            params![ok, id, name],
        )?;
        if !ok {
            failures += 1;
        }
    }
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exiftool_version_parser_accepts_12_and_newer() {
        assert_eq!(parse_exiftool_major("12.57\n"), Some(12));
        assert_eq!(parse_exiftool_major("13.55"), Some(13));
        assert_eq!(parse_exiftool_major("14.01"), Some(14));
        assert_eq!(parse_exiftool_major("bad"), None);
    }

    #[test]
    fn xml_escape_neutralizes_tags_and_controls() {
        assert_eq!(
            xml_escape("<script>&\"'a\u{0000}b</script>"),
            "&lt;script&gt;&amp;&quot;&apos;ab&lt;/script&gt;"
        );
    }
}
