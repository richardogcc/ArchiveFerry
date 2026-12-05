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
        handle
            .try_lock()
            .context("destination is busy or lacks locking support")?;
        let target = Self {
            root,
            identity,
            _handle: handle,
        };
        target.check()?;
        Ok(target)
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
        replay(&conn, &target, true)?;
        Ok(())
    })();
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
                let result = publish(target, &relative, reader, e.size, &sha);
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
    target: &Target,
    relative: &str,
    reader: &mut dyn io::Read,
    size: u64,
    sha: &str,
) -> Result<()> {
    target.check()?;
    let path = paths::output(&target.root, relative, true)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            ensure!(
                content::stream(reader, size, &mut io::sink(), false)?.sha == sha,
                "source changed during replay"
            );
            return check_file(&path, size, sha)
                .context("existing output differs; refusing replacement");
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let parent = path.parent().context("missing output directory")?;
    ensure!(
        fs2::available_space(parent)? >= size,
        "insufficient destination space"
    );
    let mut temp = tempfile::Builder::new()
        .prefix(".archiveferry-")
        .suffix(".partial")
        .tempfile_in(parent)?;
    ensure!(
        content::stream(reader, size, &mut temp, false)?.sha == sha,
        "source changed during copy"
    );
    temp.as_file().sync_all()?;
    check_file(temp.path(), size, sha).context("staged transfer verification")?;
    target.check()?;
    temp.persist_noclobber(&path)
        .context("no-clobber publication failed")?;
    File::open(parent)?.sync_all()?;
    target.check()?;
    check_file(&path, size, sha).context("published transfer verification")
}

pub fn verify(job: &Path) -> Result<()> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;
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
