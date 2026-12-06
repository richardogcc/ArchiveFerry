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
pub use restore::{export_xmp, restore_batch, restore_batch_with_progress, restore_date};
mod source;
pub use source::expand_archive_directory;
mod transfer;
pub use transfer::{
    ExecutionProfile, MigrateOptions, migrate, migrate_with_config, migrate_with_options,
    migrate_with_profile, rebind_destination, verify, verify_with_progress, verify_with_workers,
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
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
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
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-64000; PRAGMA temp_store=MEMORY;",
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

struct ScannedRow {
    part_id: i64,
    name: String,
    ordinal: u64,
    kind: &'static str,
    size: u64,
    directory: bool,
    sha: String,
    blake: String,
    target: Option<String>,
    title: Option<String>,
    captured: Option<i64>,
}

enum ScanOutcome {
    Row(ScannedRow),
    Quarantine {
        part_id: i64,
        path: String,
        ordinal: u64,
        reason: String,
    },
    Error(String),
}

fn scan_indexed_entry(
    part_id: i64,
    handle: &source::WorkerSourceHandle,
    entry: &source::IndexedEntry,
    quarantine_errors: bool,
    progress_ref: Option<&ProgressTracker>,
    cancel_flag: &AtomicBool,
) -> ScanOutcome {
    let inspector = BuiltinMediaInspector;
    let metadata_provider = GoogleTakeoutMetadataProvider;
    if cancel_flag.load(Ordering::Relaxed) {
        return ScanOutcome::Error("plan cancelled by user".to_owned());
    }
    if let Some(p) = progress_ref {
        p.set_current(&entry.name);
    }
    let by_ext = metadata::category(&entry.name);
    let read_res = handle.read_entry(entry, |reader| {
        content::stream_controlled(
            reader,
            entry.size,
            &mut io::sink(),
            by_ext == "json",
            None,
            progress_ref,
            Some(cancel_flag),
        )
    });
    match read_res {
        Ok(digest) => {
            let inspection = inspector.classify(&entry.name, &digest.prefix, entry.size);
            let sidecar = (inspection.category == "json" && !entry.directory)
                .then(|| metadata_provider.parse_sidecar(&entry.name, &digest.json));
            let kind = if entry.directory {
                "directory"
            } else {
                sidecar.as_ref().map_or(inspection.category, |s| s.kind)
            };
            if let Some(p) = progress_ref {
                let n = p.inc_files(1);
                if n.is_multiple_of(500) {
                    p.log(format!("Indexed {n} entries so far..."));
                }
            }
            ScanOutcome::Row(ScannedRow {
                part_id,
                name: entry.name.clone(),
                ordinal: entry.ordinal,
                kind,
                size: entry.size,
                directory: entry.directory,
                sha: digest.sha,
                blake: digest.blake,
                target: sidecar.as_ref().and_then(|s| s.target.clone()),
                title: sidecar.as_ref().and_then(|s| s.title.clone()),
                captured: sidecar.as_ref().and_then(|s| s.captured_epoch_utc),
            })
        }
        Err(err) => {
            if cancel_flag.load(Ordering::Relaxed) {
                return ScanOutcome::Error("plan cancelled by user".to_owned());
            }
            let msg = format!("entry {:?}: {err:#}", entry.name);
            if quarantine_errors {
                if let Some(p) = progress_ref {
                    p.log(format!("Quarantined {}: {msg}", entry.name));
                }
                ScanOutcome::Quarantine {
                    part_id,
                    path: entry.name.clone(),
                    ordinal: entry.ordinal,
                    reason: msg,
                }
            } else {
                ScanOutcome::Error(msg)
            }
        }
    }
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
    let progress_ref = options.progress.as_deref();
    let cancel_ref = options.cancel.as_deref();
    if let Some(p) = progress_ref {
        p.set_phase("scanning");
        p.log(format!("Indexing {} input source(s)...", roots.len()));
    }

    // Phase 1: Fast metadata pre-index for random-access parts (directories & ZIPs) so we know
    // exact file/byte totals from second 0 and can hash across multiple CPU cores in parallel.
    struct PartPlan {
        part_id: i64,
        path: PathBuf,
        part_str: String,
        indexed: Option<source::IndexedPart>,
    }

    let mut part_plans = Vec::with_capacity(roots.len());
    let mut all_random_access = true;
    let mut est_files = 0u64;
    let mut est_bytes = 0u64;

    for path in roots {
        if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
            bail!("plan cancelled by user");
        }
        let part_str = path.to_str().context("invalid root")?.to_owned();
        tx.execute("INSERT INTO parts(path) VALUES(?)", [&part_str])?;
        let part_id = tx.last_insert_rowid();
        let indexed = source::index_random_access_part(path, options.quarantine_errors)
            .with_context(|| format!("scanning {part_str:?}"))?;
        if let Some(ref idx) = indexed {
            est_files = est_files.saturating_add(idx.entries.len() as u64);
            est_bytes = est_bytes.saturating_add(idx.total_bytes);
        } else {
            all_random_access = false;
        }
        part_plans.push(PartPlan {
            part_id,
            path: path.clone(),
            part_str,
            indexed,
        });
    }

    if let Some(p) = progress_ref
        && all_random_access
    {
        p.set_totals(est_files, est_bytes);
        p.log(format!(
            "Found {est_files} entries ({:.1} MB) across {} source(s)",
            est_bytes as f64 / (1024.0 * 1024.0),
            part_plans.len()
        ));
    }

    let mut insert = tx.prepare_cached(
        "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,output,state,target,title,captured,error) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )?;
    let mut insert_q = tx.prepare_cached(
        "INSERT OR IGNORE INTO entries(part,path,ordinal,kind,size,sha,blake,output,state,error) VALUES(?,?,?,'quarantine',0,'','',NULL,'quarantine',?)",
    )?;

    // Record any entries already quarantined during metadata pre-indexing (e.g. symlinks).
    for pp in &part_plans {
        if let Some(ref idx) = pp.indexed {
            for q in &idx.quarantined {
                if let Some(p) = progress_ref {
                    p.log(format!("Quarantined {}: {}", q.path, q.reason));
                }
                insert_q.execute(params![
                    pp.part_id,
                    q.path,
                    i64::try_from(q.ordinal)?,
                    q.reason
                ])?;
            }
        }
    }

    // Build flat deterministic work list across all random-access parts.
    let mut work_items: Vec<(usize, usize)> = Vec::new();
    for (p_slot, pp) in part_plans.iter().enumerate() {
        if let Some(ref idx) = pp.indexed {
            for e_idx in 0..idx.entries.len() {
                work_items.push((p_slot, e_idx));
            }
        }
    }

    let max_workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 6);
    let worker_count = if work_items.len() < 8 {
        1
    } else {
        max_workers.min(work_items.len())
    };

    if !work_items.is_empty() {
        if let Some(p) = progress_ref {
            p.log(format!(
                "Hashing with {worker_count} parallel worker thread(s)..."
            ));
        }

        let abort_flag = AtomicBool::new(false);
        let next_seq = AtomicUsize::new(0);
        let quarantine_errors = options.quarantine_errors;
        let part_plans_ref = &part_plans;
        let work_items_ref = &work_items;

        if worker_count == 1 {
            let mut handles: Vec<Option<source::WorkerSourceHandle>> =
                (0..part_plans.len()).map(|_| None).collect();
            for &(p_slot, e_idx) in work_items_ref {
                if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                    bail!("plan cancelled by user");
                }
                let pp = &part_plans_ref[p_slot];
                let idx = pp.indexed.as_ref().unwrap();
                if handles[p_slot].is_none() {
                    handles[p_slot] = Some(source::WorkerSourceHandle::open(&idx.kind)?);
                }
                let handle = handles[p_slot].as_ref().unwrap();
                let outcome = scan_indexed_entry(
                    pp.part_id,
                    handle,
                    &idx.entries[e_idx],
                    quarantine_errors,
                    progress_ref,
                    cancel_ref.unwrap_or(&abort_flag),
                );
                match outcome {
                    ScanOutcome::Row(row) => {
                        insert.execute(params![
                            row.part_id,
                            row.name,
                            i64::try_from(row.ordinal)?,
                            row.kind,
                            i64::try_from(row.size)?,
                            row.sha,
                            row.blake,
                            Option::<String>::None,
                            if row.directory {
                                "inventoried"
                            } else {
                                "pending"
                            },
                            row.target,
                            row.title,
                            row.captured,
                            Option::<String>::None
                        ])?;
                    }
                    ScanOutcome::Quarantine {
                        part_id,
                        path,
                        ordinal,
                        reason,
                    } => {
                        insert_q.execute(params![
                            part_id,
                            path,
                            i64::try_from(ordinal)?,
                            reason
                        ])?;
                    }
                    ScanOutcome::Error(msg) => bail!("{msg}"),
                }
            }
        } else {
            let (tx_chan, rx_chan) = mpsc::sync_channel::<(usize, ScanOutcome)>(512);
            let mut first_err: Option<String> = None;

            thread::scope(|s| {
                for _ in 0..worker_count {
                    let tx_w = tx_chan.clone();
                    let next_ref = &next_seq;
                    let abort_ref = &abort_flag;
                    s.spawn(move || {
                        let mut handles: Vec<Option<source::WorkerSourceHandle>> =
                            (0..part_plans_ref.len()).map(|_| None).collect();
                        loop {
                            if abort_ref.load(Ordering::Relaxed)
                                || cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed))
                            {
                                break;
                            }
                            let seq = next_ref.fetch_add(1, Ordering::Relaxed);
                            if seq >= work_items_ref.len() {
                                break;
                            }
                            let (p_slot, e_idx) = work_items_ref[seq];
                            let pp = &part_plans_ref[p_slot];
                            let idx = pp.indexed.as_ref().unwrap();
                            if handles[p_slot].is_none() {
                                match source::WorkerSourceHandle::open(&idx.kind) {
                                    Ok(h) => handles[p_slot] = Some(h),
                                    Err(err) => {
                                        abort_ref.store(true, Ordering::Relaxed);
                                        let _ = tx_w.send((
                                            seq,
                                            ScanOutcome::Error(format!(
                                                "scanning {:?}: {err:#}",
                                                pp.part_str
                                            )),
                                        ));
                                        break;
                                    }
                                }
                            }
                            let handle = handles[p_slot].as_ref().unwrap();
                            let effective_cancel = cancel_ref.unwrap_or(abort_ref);
                            let outcome = scan_indexed_entry(
                                pp.part_id,
                                handle,
                                &idx.entries[e_idx],
                                quarantine_errors,
                                progress_ref,
                                effective_cancel,
                            );
                            if matches!(outcome, ScanOutcome::Error(_)) {
                                abort_ref.store(true, Ordering::Relaxed);
                            }
                            if tx_w.send((seq, outcome)).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(tx_chan);

                // Reorder completed outcomes by `seq` so SQLite `entries.id` order stays
                // 100% deterministic across runs while workers run concurrently.
                let mut pending: BTreeMap<usize, ScanOutcome> = BTreeMap::new();
                let mut next_write = 0usize;

                for (seq, outcome) in rx_chan {
                    if let ScanOutcome::Error(msg) = outcome {
                        abort_flag.store(true, Ordering::Relaxed);
                        if first_err.is_none() {
                            first_err = Some(msg);
                        }
                        break;
                    }
                    pending.insert(seq, outcome);
                    while let Some(ready) = pending.remove(&next_write) {
                        next_write += 1;
                        let write_res: Result<()> = (|| {
                            match ready {
                                ScanOutcome::Row(row) => {
                                    insert.execute(params![
                                        row.part_id,
                                        row.name,
                                        i64::try_from(row.ordinal)?,
                                        row.kind,
                                        i64::try_from(row.size)?,
                                        row.sha,
                                        row.blake,
                                        Option::<String>::None,
                                        if row.directory {
                                            "inventoried"
                                        } else {
                                            "pending"
                                        },
                                        row.target,
                                        row.title,
                                        row.captured,
                                        Option::<String>::None
                                    ])?;
                                }
                                ScanOutcome::Quarantine {
                                    part_id,
                                    path,
                                    ordinal,
                                    reason,
                                } => {
                                    insert_q.execute(params![
                                        part_id,
                                        path,
                                        i64::try_from(ordinal)?,
                                        reason
                                    ])?;
                                }
                                ScanOutcome::Error(msg) => bail!("{msg}"),
                            }
                            Ok(())
                        })();
                        if let Err(err) = write_res {
                            abort_flag.store(true, Ordering::Relaxed);
                            if first_err.is_none() {
                                first_err = Some(format!("{err:#}"));
                            }
                            break;
                        }
                    }
                    if first_err.is_some() {
                        break;
                    }
                }
            });

            if let Some(msg) = first_err {
                bail!("{msg}");
            }
            if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                bail!("plan cancelled by user");
            }
        }
    }

    // Sequential streaming fallback for `.tgz` / `.tar.gz` parts.
    for pp in &part_plans {
        if pp.indexed.is_some() {
            continue;
        }
        let part_id = pp.part_id;
        let part = pp.part_str.as_str();
        if let Some(p) = progress_ref {
            let label = pp.path.file_name().and_then(|n| n.to_str()).unwrap_or(part);
            p.log(format!("Streaming archive: {label}"));
        }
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
                if n.is_multiple_of(500) {
                    p.log(format!("Indexed {n} entries so far..."));
                }
            }
            Ok(())
        };

        if options.quarantine_errors {
            let mut on_q = |q_path: &str, ordinal: u64, reason: &str| -> Result<()> {
                if let Some(p) = progress_ref {
                    p.log(format!("Quarantined {q_path}: {reason}"));
                }
                insert_q.execute(params![part_id, q_path, i64::try_from(ordinal)?, reason])?;
                Ok(())
            };
            source::visit_quarantining(&pp.path, &mut on_q, &mut record_entry)
                .with_context(|| format!("scanning {part:?}"))?;
        } else {
            source_adapter
                .visit(&pp.path, &mut record_entry)
                .with_context(|| format!("scanning {part:?}"))?;
        }
    }

    drop(insert);
    drop(insert_q);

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

    #[test]
    fn remount_auto_verifies_existing_files_and_rejects_empty_replacement() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("src");
        let dst = temp.path().join("dst");
        let job = temp.path().join("job");
        fs::create_dir_all(&src)?;
        fs::create_dir_all(&dst)?;
        fs::write(src.join("photo.jpg"), b"\xff\xd8\xffremount-proof")?;

        plan(&job, &dst, &[src], "test")?;
        migrate(&job)?;

        // Simulate macOS/Linux SMB remount assigning a new st_dev while files remain intact.
        {
            let conn = db(&job)?;
            conn.execute("UPDATE job SET identity='999999:999999'", [])?;
        }
        // Must cryptographically verify existing destination bytes and resume/verify automatically.
        verify(&job)?;
        {
            let conn = db(&job)?;
            let ev_count: i64 = conn.query_row(
                "SELECT count(*) FROM events WHERE operation='remount-verified'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(ev_count, 1);
        }

        // Now simulate a detached mountpoint replaced with an empty directory + stale identity.
        let detached = temp.path().join("dst-detached");
        fs::rename(&dst, &detached)?;
        fs::create_dir(&dst)?;
        {
            let conn = db(&job)?;
            conn.execute("UPDATE job SET identity='888888:888888'", [])?;
        }
        // Must fail closed on both verify and explicit rebind when verified files are missing!
        assert!(verify(&job).is_err());
        assert!(rebind_destination(&job).is_err());
        Ok(())
    }
}
