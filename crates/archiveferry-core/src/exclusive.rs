//! Publication on filesystems without atomic no-replace rename.
use crate::{content, progress::ProgressTracker, transfer::Target};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    path::Path,
    sync::atomic::AtomicBool,
};

pub fn unsupported(e: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    if e.raw_os_error() == Some(rustix::io::Errno::NOTSUP.raw_os_error()) {
        return true;
    }
    e.kind() == io::ErrorKind::Unsupported
}

pub fn dir_sync_unsupported(e: &io::Error) -> bool {
    unsupported(e) || e.kind() == io::ErrorKind::InvalidInput
}

fn identity(file: &File) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata()?;
        ensure!(m.is_file(), "exclusive output is not regular");
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        anyhow::bail!("file identity unavailable")
    }
}

fn enabled(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='partial_copies' AND type='table')",
        [],
        |r| r.get(0),
    )?)
}

pub fn receipt(conn: &Connection, path: &str, sha: &str) -> Result<Option<String>> {
    if !enabled(conn)? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT identity FROM partial_copies WHERE output=? AND sha=?",
            params![path, sha],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn finish(conn: &Connection, path: &str) -> Result<()> {
    if enabled(conn)? {
        conn.execute("DELETE FROM partial_copies WHERE output=?", [path])?;
    }
    Ok(())
}

pub struct Copy<'a> {
    pub relative: &'a str,
    pub path: &'a Path,
    pub staged: &'a Path,
    pub sha: &'a str,
}

pub fn publish(
    conn: &Connection,
    target: &Target,
    copy: Copy<'_>,
    owned: Option<&str>,
) -> Result<()> {
    let mut input = File::open(copy.staged)?;
    let total = input.metadata()?.len();
    let mut options = fs::OpenOptions::new();
    options.read(true).append(true);
    let mut output = if let Some(expected) = owned {
        ensure!(
            fs::symlink_metadata(copy.path)?.is_file(),
            "partial output is not regular"
        );
        let file = options.open(copy.path)?;
        ensure!(
            identity(&file)? == expected,
            "partial was replaced; refusing to append"
        );
        file
    } else {
        conn.execute_batch("CREATE TABLE IF NOT EXISTS partial_copies(output TEXT PRIMARY KEY, sha TEXT NOT NULL,identity TEXT NOT NULL)")?;
        let file = options
            .create_new(true)
            .open(copy.path)
            .context("exclusive destination creation failed")?;
        conn.execute(
            "INSERT OR REPLACE INTO partial_copies(output,sha,identity) VALUES(?,?,?)",
            params![copy.relative, copy.sha, identity(&file)?],
        )?;
        conn.execute("INSERT INTO events(operation,detail) SELECT 'publication-capability','exclusive copy; final path visible until verified' WHERE NOT EXISTS(SELECT 1 FROM events WHERE operation='publication-capability')",[])?;
        file
    };
    let written = output.metadata()?.len();
    ensure!(written <= total, "partial exceeds planned length");
    let available = fs2::available_space(copy.path.parent().context("missing output parent")?)?;
    ensure!(
        available >= total - written,
        "insufficient free space for exclusive publication"
    );
    // Open with O_APPEND. No existing bytes are overwritten or truncated.
    output.rewind()?;
    let mut left = written;
    let mut a = [0u8; 65536];
    let mut b = [0u8; 65536];
    while left > 0 {
        let n = left.min(a.len() as u64) as usize;
        output.read_exact(&mut a[..n])?;
        input.read_exact(&mut b[..n])?;
        ensure!(
            a[..n] == b[..n],
            "partial prefix differs; refusing to append"
        );
        left -= n as u64;
    }
    ensure!(
        output.metadata()?.len() == written,
        "partial changed during validation"
    );
    target.check()?;
    ensure!(
        io::copy(&mut input, &mut output)? == total - written,
        "incomplete exclusive publication"
    );
    target.sync(&output).context("syncing exclusive output")?;
    Ok(())
}

/// Stream a brand-new output directly into an exclusively-created (`O_CREAT|O_EXCL`) destination
/// file on mounts that do not support atomic `persist_noclobber` (such as macOS SMB).
///
/// Guarantees:
/// - Never overwrites any preexisting file (`create_new(true)`).
/// - Journals `(output, sha, dev:ino)` in `partial_copies` before writing bytes so an interrupted
///   transfer can safely resume via prefix-verified `publish()`.
/// - Eliminates staging-file upload + SMB-to-SMB copy (reducing network traffic by ~3x).
#[allow(clippy::too_many_arguments)]
pub fn publish_direct_stream(
    conn: &Connection,
    target: &Target,
    relative: &str,
    path: &Path,
    reader: &mut dyn Read,
    size: u64,
    sha: &str,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS partial_copies(output TEXT PRIMARY KEY, sha TEXT NOT NULL,identity TEXT NOT NULL)",
    )?;
    let mut options = fs::OpenOptions::new();
    options.read(true).append(true).create_new(true);
    let mut output = options
        .open(path)
        .context("exclusive destination creation failed")?;
    conn.execute(
        "INSERT OR REPLACE INTO partial_copies(output,sha,identity) VALUES(?,?,?)",
        params![relative, sha, identity(&output)?],
    )?;
    conn.execute(
        "INSERT INTO events(operation,detail) SELECT 'publication-capability','direct exclusive copy; final path visible until verified' WHERE NOT EXISTS(SELECT 1 FROM events WHERE operation='publication-capability')",
        [],
    )?;
    let actual_sha = content::stream_sha_only(
        reader,
        size,
        &mut output,
        max_bytes_per_sec,
        progress,
        cancel,
    )?;
    ensure!(actual_sha == sha, "source changed during copy");
    target.sync(&output).context("syncing exclusive output")?;
    Ok(())
}
