//! Persistent local plans for immutable exports.
mod catalog;
pub use catalog::{catalog, resolve};
mod content;
mod exclusive;
mod jpeg;
mod restore;
pub use restore::restore_date;
mod metadata;
mod paths;
mod reporting;
mod source;
mod transfer;
use anyhow::{Context, Result, ensure};
pub use reporting::{audit, report, status};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
pub use transfer::{migrate, verify};

pub(crate) fn db(job: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        job.join("inventory.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    ensure!(
        matches!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            1..=3
        ),
        "unsupported inventory schema"
    );
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    Ok(conn)
}

pub(crate) fn lock(job: &Path) -> Result<fs::File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(job.join("job.lock"))?;
    f.try_lock().context("job is in use")?;
    Ok(f)
}

pub fn plan(job: &Path, destination: &Path, inputs: &[PathBuf], account: &str) -> Result<()> {
    plan_with_policy(job, destination, inputs, account, false)
}

pub fn plan_with_policy(
    job: &Path,
    destination: &Path,
    inputs: &[PathBuf],
    account: &str,
    consolidate: bool,
) -> Result<()> {
    ensure!(
        !inputs.is_empty() && !account.trim().is_empty(),
        "provide an input and account alias"
    );
    let dst = paths::existing(destination)?;
    let identity = paths::identity(&dst)?;
    let parent = job
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let job = parent.join(job.file_name().context("invalid job path")?);
    ensure!(!paths::inside(&parent, &dst)?, "state overlaps destination");
    let roots = inputs
        .iter()
        .map(|p| paths::existing(p))
        .collect::<Result<Vec<_>>>()?;
    for (i, p) in roots.iter().enumerate() {
        ensure!(
            !paths::inside(p, &dst)? && !paths::inside(&dst, p)? && !paths::inside(&parent, p)?,
            "source overlaps destination or state"
        );
        for other in &roots[..i] {
            ensure!(
                !paths::inside(p, other)? && !paths::inside(other, p)?,
                "overlapping sources"
            );
        }
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(&job)
        .context("plan needs a new job directory and an existing parent")?;
    fs::File::create_new(job.join("job.lock"))?;
    let _guard = lock(&job)?;
    let mut conn = Connection::open(job.join("inventory.sqlite"))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
    )?;
    conn.execute_batch(include_str!("schema.sql"))?;
    conn.execute(
        "INSERT INTO job(destination,identity,account,engine) VALUES(?,?,?,?)",
        params![dst.to_str(), identity, account, env!("CARGO_PKG_VERSION")],
    )?;
    if let Err(e) = inventory(&mut conn, &roots, account, consolidate) {
        conn.execute(
            "INSERT INTO events(operation,detail) VALUES('plan-error',?)",
            [format!("{e:#}")],
        )?;
        return Err(e);
    }
    Ok(())
}

fn inventory(
    conn: &mut Connection,
    roots: &[PathBuf],
    account: &str,
    consolidate: bool,
) -> Result<()> {
    let tx = conn.transaction()?;
    for path in roots {
        let part = path.to_str().context("invalid root")?;
        tx.execute("INSERT INTO parts(path) VALUES(?)", [part])?;
        let part_id = tx.last_insert_rowid();
        let mut insert = tx.prepare_cached("INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,output,state,target,title,captured) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)")?;
        source::visit(path, &mut |e, reader| {
            let category = metadata::category(e.name);
            let digest = content::stream(reader, e.size, &mut io::sink(), category == "json")?;
            let category = metadata::signature(&digest.prefix).unwrap_or(category);
            let sidecar = (category == "json" && !e.directory)
                .then(|| metadata::Sidecar::parse(e.name, &digest.json));
            let kind = if e.directory {
                "directory"
            } else {
                sidecar.as_ref().map_or(category, |s| s.kind)
            };
            let key =
                blake3::hash(&serde_json::to_vec(&(account, part, e.name, e.ordinal))?).to_hex();
            let output = (!e.directory).then(|| {
                if consolidate {
                    let namespace = blake3::hash(account.as_bytes()).to_hex();
                    let extension = e
                        .name
                        .rsplit('/')
                        .next()
                        .and_then(|n| n.rsplit_once('.'))
                        .map(|(_, x)| x.to_ascii_lowercase())
                        .filter(|x| x.len() <= 10 && x.bytes().all(|b| b.is_ascii_alphanumeric()))
                        .unwrap_or_default();
                    let name = format!("{}-{}", &namespace[..16], digest.sha);
                    if extension.is_empty() {
                        name
                    } else {
                        format!("{name}.{extension}")
                    }
                } else {
                    metadata::output_name(e.name, key.as_str())
                }
            });
            insert.execute(params![
                part_id,
                e.name,
                i64::try_from(e.ordinal)?,
                kind,
                i64::try_from(e.size)?,
                digest.sha,
                digest.blake,
                output,
                if e.directory {
                    "inventoried"
                } else {
                    "pending"
                },
                sidecar.as_ref().and_then(|s| s.target.as_ref()),
                sidecar.as_ref().and_then(|s| s.title.as_ref()),
                sidecar.as_ref().and_then(|s| s.captured)
            ])?;
            Ok(())
        })
        .with_context(|| format!("scanning {part:?}"))?;
    }
    tx.execute_batch(include_str!("reconcile.sql"))?;
    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('duplicates',?)",
        [if consolidate {
            "consolidate-exact"
        } else {
            "keep-all"
        }],
    )?;
    let conflict:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM entries WHERE output IS NOT NULL GROUP BY output HAVING min(sha)<>max(sha) OR min(size)<>max(size))",[],|r|r.get(0))?;
    ensure!(
        !conflict,
        "conflicting output identities; plan cannot execute"
    );
    tx.execute("UPDATE job SET ready=1", [])?;
    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('plan','inventory complete')",
        [],
    )?;
    tx.commit()?;
    Ok(())
}
