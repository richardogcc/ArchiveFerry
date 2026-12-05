use crate::{content, db, lock, paths, source};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub(crate) struct Target {
    pub(crate) root: PathBuf,
    identity: String,
    _handle: File,
    directory_locked: bool,
    used_posix_sync: std::cell::Cell<bool>,
}
impl Target {
    pub(crate) fn open(conn: &Connection) -> Result<Self> {
        let (root, identity, ready): (String, String, bool) =
            conn.query_row("SELECT destination,identity,ready FROM job", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        ensure!(
            ready,
            "inventory incomplete; inspect status and create a fresh plan"
        );
        let root = PathBuf::from(root);
        let handle = File::open(&root)?;
        // Keep mutual exclusion with earlier local clients. macOS SMB rejects
        // directory flock with EISDIR but supports locks on regular files.
        let directory_locked = match handle.try_lock() {
            Ok(()) => true,
            Err(fs::TryLockError::Error(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::IsADirectory | io::ErrorKind::Unsupported
                ) =>
            {
                false
            }
            Err(e) => return Err(e).context("destination directory is busy or inaccessible"),
        };
        let target = Self {
            root,
            identity,
            _handle: handle,
            directory_locked,
            used_posix_sync: std::cell::Cell::new(false),
        };
        target.check()?;
        Ok(target)
    }
    pub(crate) fn lock_files(&self, write: bool) -> Result<Option<File>> {
        self.check()?;
        let path = self.root.join(".archiveferry-write.lock");
        let open_existing = || -> Result<File> {
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                metadata.is_file() && metadata.len() == 0,
                "destination lock path is occupied"
            );
            Ok(fs::OpenOptions::new().read(true).write(write).open(&path)?)
        };
        let file = if write {
            match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => open_existing()?,
                Err(e) => return Err(e.into()),
            }
        } else {
            // Jobs written by older clients on a directory-locking filesystem
            // may lack the sentinel; verification remains entirely read-only.
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && self.directory_locked => {
                    return Ok(None);
                }
                Err(e) => return Err(e).context("destination lock unavailable"),
                Ok(_) => open_existing()?,
            }
        };
        if write {
            file.try_lock()
        } else {
            file.try_lock_shared()
        }
        .context("another process holds the destination lock")?;
        self.check()?;
        Ok(Some(file))
    }
    pub(crate) fn sync(&self, file: &File) -> io::Result<()> {
        let result = file.sync_all();
        #[cfg(target_os = "macos")]
        if result.as_ref().is_err_and(crate::exclusive::unsupported) {
            // SMB may reject Darwin F_FULLFSYNC while implementing POSIX fsync.
            rustix::fs::fsync(file)?;
            self.used_posix_sync.set(true);
            return Ok(());
        }
        result
    }

    pub(crate) fn record_sync(&self, conn: &Connection) -> Result<()> {
        if self.used_posix_sync.get() {
            conn.execute("INSERT INTO events(operation,detail) SELECT 'sync-capability','destination accepted POSIX fsync; Darwin full sync unsupported' WHERE NOT EXISTS(SELECT 1 FROM events WHERE operation='sync-capability')",[])?;
        }
        Ok(())
    }

    pub(crate) fn check(&self) -> Result<()> {
        ensure!(
            paths::identity(&self.root)? == self.identity,
            "destination identity changed; restore the original mount"
        );
        Ok(())
    }
}

pub(crate) fn check_file(path: &Path, size: u64, sha: &str) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && m.len() == size,
        "unexpected destination type or length"
    );
    let digest = content::stream(&mut File::open(path)?, size, &mut io::sink(), false)?;
    ensure!(digest.sha == sha, "SHA-256 mismatch");
    Ok(())
}

pub fn migrate(job: &Path) -> Result<()> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;
    let result = (|| {
        replay(&conn, &target, false)?;
        let _destination_guard = target.lock_files(true)?;
        replay(&conn, &target, true)?;
        Ok(())
    })();
    target.record_sync(&conn)?;
    log_outcome(&conn, "migrate", &result)?;
    result
}

fn log_outcome(conn: &Connection, op: &str, result: &Result<()>) -> Result<()> {
    let text = result
        .as_ref()
        .map(|_| "complete".to_owned())
        .unwrap_or_else(|e| format!("{e:#}"));
    conn.execute(
        "INSERT INTO events(operation,detail) VALUES(?,?)",
        params![op, text],
    )?;
    Ok(())
}

fn replay(conn: &Connection, target: &Target, copy: bool) -> Result<()> {
    let mut parts = conn.prepare("SELECT id,path FROM parts ORDER BY id")?;
    let mut lookup = conn.prepare(
        "SELECT id,kind,size,sha,output FROM entries WHERE part=? AND path=? AND ordinal=?",
    )?;
    let mut seen: i64 = 0;
    for part in parts.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (part_id, path) = part?;
        source::visit(Path::new(&path), &mut |e, reader| {
            let (id, kind, size, sha, output): (i64, String, i64, String, Option<String>) = lookup
                .query_row(params![part_id, e.name, i64::try_from(e.ordinal)?], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .context("entry missing from plan; create a new job")?;
            ensure!(
                u64::try_from(size)? == e.size && e.directory == (kind == "directory"),
                "source changed since planning"
            );
            seen += 1;
            if copy && let Some(relative) = output {
                let result = publish(conn, target, &relative, reader, e.size, &sha);
                if let Err(e) = result {
                    conn.execute(
                        "UPDATE entries SET state='failed',error=? WHERE id=?",
                        params![format!("{e:#}"), id],
                    )?;
                    return Err(e);
                }
                conn.execute(
                    "UPDATE entries SET state='verified',error=NULL WHERE id=?",
                    [id],
                )?;
            } else {
                ensure!(
                    content::stream(reader, e.size, &mut io::sink(), false)?.sha == sha,
                    "source digest changed; create a fresh plan"
                );
            }
            Ok(())
        })
        .with_context(|| format!("source part {part_id}"))?;
    }
    let count: i64 = conn.query_row("SELECT count(*) FROM entries", [], |r| r.get(0))?;
    ensure!(
        seen == count,
        "source inventory changed; expected {count}, found {seen}"
    );
    target.check()
}

pub(crate) fn publish(
    conn: &Connection,
    target: &Target,
    relative: &str,
    reader: &mut dyn io::Read,
    size: u64,
    sha: &str,
) -> Result<()> {
    target.check()?;
    let path = paths::output(&target.root, relative, true)?;
    let owned = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(meta.is_file(), "existing output is not regular");
            if check_file(&path, size, sha).is_ok() {
                ensure!(
                    content::stream(reader, size, &mut io::sink(), false)?.sha == sha,
                    "source changed during replay"
                );
                crate::exclusive::finish(conn, relative)?;
                return Ok(());
            }
            Some(
                crate::exclusive::receipt(conn, relative, sha)?
                    .context("existing output differs; refusing replacement")?,
            )
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let parent = path.parent().context("missing output directory")?;
    ensure!(
        fs2::available_space(parent).context("querying destination free space")? >= size,
        "insufficient destination space"
    );
    let mut temp = tempfile::Builder::new()
        .prefix(".archiveferry-")
        .suffix(".partial")
        .tempfile_in(parent)
        .context("creating destination staging file")?;
    ensure!(
        content::stream(reader, size, &mut temp, false)?.sha == sha,
        "source changed during copy"
    );
    target
        .sync(temp.as_file())
        .context("syncing staged payload")?;
    check_file(temp.path(), size, sha).context("staged transfer verification")?;
    target.check()?;
    let exclusive_copy = |staged: &Path, receipt: Option<&str>| {
        crate::exclusive::publish(
            conn,
            target,
            crate::exclusive::Copy {
                relative,
                path: &path,
                staged,
                sha,
            },
            receipt,
        )
    };
    if let Some(identity) = owned.as_deref() {
        exclusive_copy(temp.path(), Some(identity))?;
    } else {
        match temp.persist_noclobber(&path) {
            Ok(_) => (),
            Err(e) if crate::exclusive::unsupported(&e.error) => {
                exclusive_copy(e.file.path(), None)?
            }
            Err(e) => return Err(e).context("no-clobber publication failed"),
        }
    }
    target
        .sync(&File::open(parent)?)
        .context("syncing publication directory")?;
    target.check()?;
    check_file(&path, size, sha).context("published transfer verification")?;
    crate::exclusive::finish(conn, relative)
}

pub fn verify(job: &Path) -> Result<()> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;
    let _destination_guard = target.lock_files(false)?;
    let result = verify_entries(&conn, &target);
    log_outcome(&conn, "verify", &result)?;
    result
}

fn verify_entries(conn: &Connection, target: &Target) -> Result<()> {
    let mut stmt =
        conn.prepare("SELECT id,output,size,sha FROM entries WHERE output IS NOT NULL")?;
    let mut rows = stmt.query([])?;
    let mut failures = 0;
    while let Some(row) = rows.next()? {
        target.check()?;
        let id: i64 = row.get(0)?;
        let relative: String = row.get(1)?;
        let size = u64::try_from(row.get::<_, i64>(2)?)?;
        let sha: String = row.get(3)?;
        let result =
            paths::output(&target.root, &relative, false).and_then(|p| check_file(&p, size, &sha));
        let error = result.err().map(|e| format!("{e:#}"));
        let state = if error.is_some() {
            failures += 1;
            "failed"
        } else {
            "verified"
        };
        conn.execute(
            "UPDATE entries SET state=?,error=? WHERE id=?",
            params![state, error, id],
        )?;
    }
    target.check()?;
    failures += crate::restore::verify_derivatives(conn, target)?;
    if failures > 0 {
        bail!("{failures} outputs failed verification; inspect report")
    }
    Ok(())
}
