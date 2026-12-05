//! Persistent local plans for immutable exports.
pub mod adapters;
pub mod albums;
pub use albums::{AlbumExportMode, export_albums};
mod catalog;
pub use catalog::{catalog, catalog_with_options, list_conflicts, resolve};
pub mod config;
pub use config::AppConfig;
mod content;
pub mod contracts;
pub mod dedup;
pub use dedup::analyze_duplicates;
mod exclusive;
pub mod exiftool;
pub mod incremental;
pub use incremental::diff_jobs;
pub mod inspect;
pub use inspect::inspect_job;
mod jpeg;
mod metadata;
mod paths;
pub mod progress;
pub use progress::ProgressTracker;
mod reconcile;
pub use reconcile::LayoutTemplate;
mod reporting;
pub use reporting::{ReportFormat, audit, report, report_with_options, status};
mod restore;
pub use restore::{export_xmp, restore_batch, restore_date};
mod source;
pub use source::expand_archive_directory;
mod transfer;
pub use transfer::{
    ExecutionProfile, MigrateOptions, migrate, migrate_with_config, migrate_with_options,
    migrate_with_profile, verify, verify_with_workers,
};

use crate::{
    contracts::{MediaInspector, MetadataProvider, MetadataReconciler, SourceAdapter},
    inspect::BuiltinMediaInspector,
    metadata::GoogleTakeoutMetadataProvider,
    reconcile::TakeoutMetadataReconciler,
    source::LocalSourceAdapter,
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Configuration options for creating a persistent migration plan.
#[derive(Clone, Default)]
pub struct PlanOptions<'a> {
    pub consolidate_exact: bool,
    pub template: LayoutTemplate,
    pub quarantine_errors: bool,
    pub previous_job: Option<&'a Path>,
    pub progress: Option<Arc<ProgressTracker>>,
    pub cancel: Option<Arc<AtomicBool>>,
}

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
    plan_with_config(job, destination, inputs, account, &PlanOptions::default())
}

pub fn plan_with_policy(
    job: &Path,
    destination: &Path,
    inputs: &[PathBuf],
    account: &str,
    consolidate: bool,
) -> Result<()> {
    plan_with_config(
        job,
        destination,
        inputs,
        account,
        &PlanOptions {
            consolidate_exact: consolidate,
            ..PlanOptions::default()
        },
    )
}

pub fn plan_with_options(
    job: &Path,
    destination: &Path,
    inputs: &[PathBuf],
    account: &str,
    consolidate: bool,
    template: LayoutTemplate,
) -> Result<()> {
    plan_with_config(
        job,
        destination,
        inputs,
        account,
        &PlanOptions {
            consolidate_exact: consolidate,
            template,
            ..PlanOptions::default()
        },
    )
}

pub fn plan_with_config(
    job: &Path,
    destination: &Path,
    inputs: &[PathBuf],
    account: &str,
    options: &PlanOptions<'_>,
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
    let mut roots = Vec::new();
    for raw in inputs {
        let canon = paths::existing(raw)?;
        ensure!(
            !paths::inside(&canon, &dst)?
                && !paths::inside(&dst, &canon)?
                && !paths::inside(&parent, &canon)?,
            "source overlaps destination or state"
        );
        if let Some(archives) = source::expand_archive_directory(&canon) {
            if let Some(ref p) = options.progress {
                let label = canon
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("folder");
                p.log(format!(
                    "Detected {} archive(s) inside {label}; opening automatically",
                    archives.len()
                ));
            }
            for archive in archives {
                roots.push(paths::existing(&archive)?);
            }
        } else {
            roots.push(canon);
        }
    }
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
    if let Err(e) = inventory(&mut conn, &roots, account, &identity, options) {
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
    dest_identity: &str,
    options: &PlanOptions<'_>,
) -> Result<()> {
    let source_adapter = LocalSourceAdapter;
    let metadata_provider = GoogleTakeoutMetadataProvider;
    let inspector = BuiltinMediaInspector;
    let reconciler = TakeoutMetadataReconciler;

    let tx = conn.transaction()?;
    if let Some(ref p) = options.progress {
        p.set_phase("scanning");
        p.log(format!("Scanning {} input source(s)...", roots.len()));
    }
    for (part_idx, path) in roots.iter().enumerate() {
        let part = path.to_str().context("invalid root")?;
        if let Some(ref p) = options.progress {
            let label = path.file_name().and_then(|n| n.to_str()).unwrap_or(part);
            p.log(format!(
                "Reading source {}/{}: {label}",
                part_idx + 1,
                roots.len()
            ));
        }
        tx.execute("INSERT INTO parts(path) VALUES(?)", [part])?;
        let part_id = tx.last_insert_rowid();
        let mut insert = tx.prepare_cached(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,output,state,target,title,captured,error) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;
        let progress_ref = options.progress.as_deref();
        let cancel_ref = options.cancel.as_deref();
        let mut record_entry = |e: source::Entry<'_>, reader: &mut dyn io::Read| -> Result<()> {
            if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                bail!("plan cancelled by user");
            }
            if let Some(p) = progress_ref {
                p.set_current(e.name);
            }
            let by_ext = metadata::category(e.name);
            let digest = content::stream_controlled(
                reader,
                e.size,
                &mut io::sink(),
                by_ext == "json",
                None,
                progress_ref,
                cancel_ref,
            )?;
            let inspection = inspector.classify(e.name, &digest.prefix, e.size);
            let sidecar = (inspection.category == "json" && !e.directory)
                .then(|| metadata_provider.parse_sidecar(e.name, &digest.json));
            let kind = if e.directory {
                "directory"
            } else {
                sidecar.as_ref().map_or(inspection.category, |s| s.kind)
            };
            insert.execute(params![
                part_id,
                e.name,
                i64::try_from(e.ordinal)?,
                kind,
                i64::try_from(e.size)?,
                digest.sha,
                digest.blake,
                Option::<String>::None,
                if e.directory {
                    "inventoried"
                } else {
                    "pending"
                },
                sidecar.as_ref().and_then(|s| s.target.as_ref()),
                sidecar.as_ref().and_then(|s| s.title.as_ref()),
                sidecar.as_ref().and_then(|s| s.captured_epoch_utc),
                Option::<String>::None
            ])?;
            if let Some(p) = progress_ref {
                let n = p.inc_files(1);
                if n.is_multiple_of(250) {
                    p.log(format!("Indexed {n} entries so far..."));
                }
            }
            Ok(())
        };

        if options.quarantine_errors {
            let mut insert_q = tx.prepare_cached(
                "INSERT OR IGNORE INTO entries(part,path,ordinal,kind,size,sha,blake,output,state,error) VALUES(?,?,?,'quarantine',0,'','',NULL,'quarantine',?)",
            )?;
            let mut on_q = |q_path: &str, ordinal: u64, reason: &str| -> Result<()> {
                if let Some(p) = progress_ref {
                    p.log(format!("Quarantined {q_path}: {reason}"));
                }
                insert_q.execute(params![part_id, q_path, i64::try_from(ordinal)?, reason])?;
                Ok(())
            };
            source::visit_quarantining(path, &mut on_q, &mut record_entry)
                .with_context(|| format!("scanning {part:?}"))?;
        } else {
            source_adapter
                .visit(path, &mut record_entry)
                .with_context(|| format!("scanning {part:?}"))?;
        }
    }

    if let Some(ref p) = options.progress {
        p.set_phase("reconciling");
        p.set_current("");
    }
    let summary = reconciler.reconcile(&tx)?;
    if let Some(ref p) = options.progress {
        p.set_phase("assigning-layout");
    }
    reconcile::assign_outputs(&tx, account, options.consolidate_exact, options.template)?;

    if let Some(prev) = options.previous_job {
        incremental::apply_previous_job_reuse(&tx, prev, account, dest_identity)?;
    }

    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('reconcile',?)",
        [json!({
            "version": reconciler.version(),
            "exact": summary.exact,
            "unicode_normalized": summary.unicode_normalized,
            "takeout_heuristic": summary.takeout_heuristic,
            "ambiguous": summary.ambiguous,
            "title_conflict": summary.title_conflict,
            "orphan": summary.orphan,
            "template": options.template.as_str(),
            "quarantine_errors": options.quarantine_errors
        })
        .to_string()],
    )?;
    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('duplicates',?)",
        [if options.consolidate_exact {
            "consolidate-exact"
        } else {
            "keep-all"
        }],
    )?;
    let conflict: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM entries WHERE output IS NOT NULL GROUP BY lower(output) HAVING min(sha)<>max(sha) OR min(size)<>max(size))",
        [],
        |r| r.get(0),
    )?;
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

/// Safely delete a local ArchiveFerry job state folder (`inventory.sqlite` / `job.lock`)
/// strictly confined as a direct child of `state_root`. Never touches source or destination data.
pub fn delete_job_state(state_root: &Path, job: &Path) -> Result<()> {
    let root_canon = state_root
        .canonicalize()
        .context("invalid jobs state root")?;
    let meta = fs::symlink_metadata(job).context("job directory not found")?;
    ensure!(
        !meta.is_symlink() && meta.is_dir(),
        "job path must be a local directory"
    );
    let job_canon = job.canonicalize().context("invalid job directory")?;
    ensure!(
        job_canon.parent() == Some(root_canon.as_path()),
        "refusing to delete job outside local jobs state directory"
    );
    ensure!(
        job_canon.join("inventory.sqlite").is_file(),
        "directory does not appear to be an ArchiveFerry job"
    );
    if job_canon.join("job.lock").is_file() {
        let guard =
            lock(&job_canon).context("job is currently active; pause or cancel it first")?;
        drop(guard);
    }
    fs::remove_dir_all(&job_canon).context("failed to remove local job state directory")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_job_state_removes_only_confined_idle_job_folders() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("jobs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&outside)?;

        let job = root.join("migracion-1");
        fs::create_dir(&job)?;
        fs::write(job.join("inventory.sqlite"), b"placeholder")?;
        fs::write(job.join("job.lock"), b"")?;

        // Outside directory must be rejected even if it contains inventory.sqlite
        fs::write(outside.join("inventory.sqlite"), b"placeholder")?;
        assert!(delete_job_state(&root, &outside).is_err());
        assert!(outside.exists());

        // Non-job directory inside root must be rejected
        let non_job = root.join("not-a-job");
        fs::create_dir(&non_job)?;
        assert!(delete_job_state(&root, &non_job).is_err());
        assert!(non_job.exists());

        // Valid idle job folder is cleanly removed
        delete_job_state(&root, &job)?;
        assert!(!job.exists());
        Ok(())
    }
}
