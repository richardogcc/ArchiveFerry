use crate::{
    db, jpeg, lock, paths,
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
        .context("ExifTool 13.x is required for JPEG date restoration")?;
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
    ensure!(
        size as u64 <= MAX_JPEG,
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
        version.trim().starts_with("13."),
        "restoration validated with ExifTool 13.x"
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
    if !has_derivatives(&conn)? {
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
        let backup =
            Connection::open_with_flags(&name, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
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
    }

    conn.execute("INSERT OR IGNORE INTO restorations(media,sidecar,output,source_sha,sha,size,date,tool) VALUES(?,?,?,?,?,?,?,?)",params![media,sidecar,out,sha,processed,bytes,date,version.trim()])?;
    conn.execute(
        "UPDATE restorations SET verified=0 WHERE media=? AND output=?",
        params![media, out],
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
        "UPDATE restorations SET verified=1 WHERE media=? AND output=?",
        params![media, out],
    )?;
    conn.execute("INSERT INTO events(operation,detail) VALUES('restore-date',?)",[json!({"media":media,"sidecar":sidecar,"original":sha,"derived":processed,"utc":date,"output":out}).to_string()])?;
    Ok(
        json!({"media_id":media,"sidecar_id":sidecar,"original_sha256":sha,"processed_sha256":processed,"verified_destination_sha256":processed,"output":out,"capture_utc":date,"offset":"+00:00","exiftool":version.trim()}),
    )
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
