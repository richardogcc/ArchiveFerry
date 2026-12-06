use crate::{
    content,
    contracts::{AuditLogger, DestinationAdapter, DestinationCapabilities, IntegrityVerifier},
    db, lock, paths,
    progress::ProgressTracker,
    source,
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

/// Runtime controls for migration execution (profile, throttling, error handling, cancellation).
#[derive(Clone, Default)]
pub struct MigrateOptions {
    pub profile: ExecutionProfile,
    pub continue_on_error: bool,
    pub max_bandwidth_mbps: Option<u64>,
    pub progress_stderr: bool,
    /// When true, preflight validates entry counts, sizes and types without re-hashing every byte
    /// beforehand; every file's 256-bit SHA-256 is still strictly verified on the fly during copy.
    pub fast_preflight: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub progress: Option<Arc<ProgressTracker>>,
}

/// Resource and checkpoint batching profile for migration execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionProfile {
    /// Smallest checkpoint batches (16 files) and strictest per-file durability.
    Eco,
    /// Default balanced batching (64 files) with deduplicated directory syncs.
    #[default]
    Balanced,
    /// Larger checkpoint batches (256 files) to minimize disk flush overhead on large libraries.
    Performance,
}

impl ExecutionProfile {
    pub fn batch_size(self) -> usize {
        match self {
            Self::Eco => 16,
            Self::Balanced => 64,
            Self::Performance => 256,
        }
    }

    pub fn per_file_dir_sync(self) -> bool {
        matches!(self, Self::Eco)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eco => "eco",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn preflight_workers(self) -> usize {
        let cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        match self {
            Self::Eco => cpus.clamp(1, 2),
            Self::Balanced => cpus.clamp(1, 4),
            Self::Performance => cpus.clamp(1, 6),
        }
    }

    pub fn copy_workers(self) -> usize {
        let cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        match self {
            Self::Eco => 1,
            Self::Balanced => cpus.clamp(1, 3),
            Self::Performance => cpus.clamp(1, 6),
        }
    }
}

/// Standard SHA-256 stream integrity verifier implementing `IntegrityVerifier`.
pub struct Sha256IntegrityVerifier;

impl IntegrityVerifier for Sha256IntegrityVerifier {
    fn verify_stream(
        &self,
        input: &mut dyn Read,
        expected_size: u64,
        out: &mut dyn Write,
        expected_sha256: &str,
    ) -> Result<()> {
        let sha = content::stream_sha_only(input, expected_size, out, None, None, None)?;
        ensure!(sha == expected_sha256, "SHA-256 mismatch");
        Ok(())
    }
}

/// SQLite-backed append-only event audit logger implementing `AuditLogger`.
pub struct SqliteAuditLogger<'a>(pub &'a Connection);

impl AuditLogger for SqliteAuditLogger<'_> {
    fn record(&self, operation: &str, detail: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO events(operation,detail) VALUES(?,?)",
            params![operation, detail],
        )?;
        Ok(())
    }
}

pub(crate) struct Target {
    pub(crate) root: PathBuf,
    identity: String,
    _handle: File,
    directory_locked: bool,
    used_posix_sync: AtomicBool,
    skipped_dir_sync: AtomicBool,
    noclobber_unsupported: AtomicBool,
    cached_free_space: std::sync::Mutex<Option<(u64, u32)>>,
}

impl DestinationAdapter for Target {
    fn capabilities(&self) -> DestinationCapabilities {
        DestinationCapabilities {
            id: "local-or-mounted-filesystem",
            supports_atomic_noclobber: !self.noclobber_unsupported.load(Ordering::Relaxed),
            supports_directory_lock: self.directory_locked,
            supports_full_fsync: !self.used_posix_sync.load(Ordering::Relaxed),
            verifies_mount_identity: true,
        }
    }

    fn check_identity(&self) -> Result<()> {
        self.check()
    }

    fn verify_file(&self, relative: &str, size: u64, expected_sha256: &str) -> Result<()> {
        let path = paths::output(&self.root, relative, false)?;
        check_file(&path, size, expected_sha256)
    }
}

/// When a mounted NAS share (SMB/NFS) or external drive is unmounted and remounted on macOS/Linux,
/// the kernel assigns a new VFS device ID (`st_dev`) even though the physical share and files are
/// identical. Rather than silently trusting the new mount, prove cryptographically that up to 3
/// previously verified non-empty outputs exist at `root` and match their recorded 256-bit SHA-256.
pub(crate) fn verify_or_reconcile_remount(
    conn: &Connection,
    root: &Path,
    recorded_identity: &str,
) -> Result<String> {
    let current = paths::identity(root)?;
    if current == recorded_identity {
        return Ok(current);
    }
    let samples: Vec<(String, u64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT output,size,sha FROM entries WHERE state='verified' AND output IS NOT NULL AND size>0 ORDER BY id LIMIT 3",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push((
                r.get::<_, String>(0)?,
                u64::try_from(r.get::<_, i64>(1)?)?,
                r.get::<_, String>(2)?,
            ));
        }
        out
    };
    if samples.is_empty() {
        bail!("destination identity changed; restore the original mount");
    }
    for (relative, size, sha) in &samples {
        let Ok(path) = paths::output(root, relative, false) else {
            bail!("destination identity changed; restore the original mount");
        };
        if check_file(&path, *size, sha).is_err() {
            bail!("destination identity changed; restore the original mount");
        }
    }
    conn.execute("UPDATE job SET identity=?", [&current])?;
    SqliteAuditLogger(conn).record(
        "remount-verified",
        &format!(
            "destination mount ID changed from {recorded_identity} to {current}; cryptographically verified via {} existing destination file(s)",
            samples.len()
        ),
    )?;
    Ok(current)
}

/// Explicitly confirm a remounted destination for a planned job whose mount ID (`st_dev`) changed
/// (for example after rebooting a NAS or reconnecting an external drive before copying any files).
/// If files were already verified on the destination, still requires cryptographic SHA-256 proof
/// so a partially completed job can never be rebound to an empty or wrong disk.
pub fn rebind_destination(job: &Path) -> Result<serde_json::Value> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let (root_str, recorded_identity, ready): (String, String, bool) =
        conn.query_row("SELECT destination,identity,ready FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    ensure!(
        ready,
        "inventory incomplete; inspect status and create a fresh plan"
    );
    let root = paths::existing(Path::new(&root_str))
        .context("destination folder is not currently mounted or accessible")?;
    let current = paths::identity(&root)?;
    if current == recorded_identity {
        return crate::reporting::status(job);
    }
    let verified_nonempty: i64 = conn.query_row(
        "SELECT count(*) FROM entries WHERE state='verified' AND output IS NOT NULL AND size>0",
        [],
        |r| r.get(0),
    )?;
    if verified_nonempty > 0 {
        verify_or_reconcile_remount(&conn, &root, &recorded_identity)?;
    } else {
        conn.execute("UPDATE job SET identity=?", [&current])?;
        SqliteAuditLogger(&conn).record(
            "remount-confirmed",
            &format!(
                "user confirmed remounted destination; mount ID updated from {recorded_identity} to {current}"
            ),
        )?;
    }
    crate::reporting::status(job)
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
        let active_identity = verify_or_reconcile_remount(conn, &root, &identity)?;
        let target = Self {
            root,
            identity: active_identity,
            _handle: handle,
            directory_locked,
            used_posix_sync: AtomicBool::new(false),
            skipped_dir_sync: AtomicBool::new(false),
            noclobber_unsupported: AtomicBool::new(false),
            cached_free_space: std::sync::Mutex::new(None),
        };
        target.check()?;
        Ok(target)
    }

    pub(crate) fn is_noclobber_unsupported(&self) -> bool {
        self.noclobber_unsupported.load(Ordering::Relaxed)
    }

    pub(crate) fn mark_noclobber_unsupported(&self) {
        self.noclobber_unsupported.store(true, Ordering::Relaxed);
    }

    /// Probe once whether the destination supports atomic `persist_noclobber` using a 0-byte temp
    /// file (deleted immediately), avoiding wasted staged uploads on macOS SMB mounts.
    pub(crate) fn probe_noclobber(&self) {
        let Ok(temp) = tempfile::Builder::new()
            .prefix(".archiveferry-probe-")
            .suffix(".tmp")
            .tempfile_in(&self.root)
        else {
            return;
        };
        let dst = self
            .root
            .join(format!(".archiveferry-probe-dst-{}", std::process::id()));
        let _ = fs::remove_file(&dst);
        match temp.persist_noclobber(&dst) {
            Ok(_) => {
                let _ = fs::remove_file(&dst);
            }
            Err(e) if crate::exclusive::unsupported(&e.error) => {
                self.mark_noclobber_unsupported();
            }
            Err(_) => {
                let _ = fs::remove_file(&dst);
            }
        }
    }

    /// Cached free-space check: queries `statvfs` once every 64 files (or whenever remaining
    /// headroom drops below `needed + 64 MiB`), avoiding tens of thousands of SMB network RPCs.
    pub(crate) fn ensure_space(&self, dir: &Path, needed: u64) -> Result<()> {
        const REFRESH_EVERY: u32 = 64;
        const HEADROOM: u64 = 64 * 1024 * 1024;
        if let Ok(mut guard) = self.cached_free_space.lock()
            && let Some((avail, uses)) = *guard
            && uses < REFRESH_EVERY
            && avail >= needed.saturating_add(HEADROOM)
        {
            *guard = Some((avail.saturating_sub(needed), uses + 1));
            return Ok(());
        }
        let fresh = fs2::available_space(dir).context("querying destination free space")?;
        ensure!(fresh >= needed, "insufficient destination space");
        if let Ok(mut guard) = self.cached_free_space.lock() {
            *guard = Some((fresh.saturating_sub(needed), 1));
        }
        Ok(())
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
            self.used_posix_sync.store(true, Ordering::Relaxed);
            return Ok(());
        }
        result
    }

    pub(crate) fn sync_dir(&self, dir: &Path) -> Result<()> {
        let handle = File::open(dir)?;
        match self.sync(&handle) {
            Ok(()) => Ok(()),
            Err(e) if crate::exclusive::dir_sync_unsupported(&e) => {
                self.skipped_dir_sync.store(true, Ordering::Relaxed);
                Ok(())
            }
            Err(e) => Err(e).context("syncing publication directory"),
        }
    }

    pub(crate) fn record_sync(&self, conn: &Connection) -> Result<()> {
        if self.used_posix_sync.load(Ordering::Relaxed) {
            conn.execute("INSERT INTO events(operation,detail) SELECT 'sync-capability','destination accepted POSIX fsync; Darwin full sync unsupported' WHERE NOT EXISTS(SELECT 1 FROM events WHERE operation='sync-capability')",[])?;
        }
        if self.skipped_dir_sync.load(Ordering::Relaxed) {
            conn.execute("INSERT INTO events(operation,detail) SELECT 'dir-sync-capability','destination rejected directory fsync; file sync still enforced' WHERE NOT EXISTS(SELECT 1 FROM events WHERE operation='dir-sync-capability')",[])?;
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
    Sha256IntegrityVerifier.verify_stream(&mut File::open(path)?, size, &mut io::sink(), sha)
}

fn destination_matches_fast(root: &Path, relative: &str, size: u64) -> bool {
    paths::output(root, relative, false)
        .and_then(|p| Ok(fs::symlink_metadata(&p)?))
        .is_ok_and(|m| m.is_file() && m.len() == size)
}

pub fn migrate(job: &Path) -> Result<()> {
    migrate_with_options(job, ExecutionProfile::Balanced, false)
}

pub fn migrate_with_profile(job: &Path, profile: ExecutionProfile) -> Result<()> {
    migrate_with_options(job, profile, false)
}

pub fn migrate_with_options(
    job: &Path,
    profile: ExecutionProfile,
    continue_on_error: bool,
) -> Result<()> {
    migrate_with_config(
        job,
        &MigrateOptions {
            profile,
            continue_on_error,
            ..MigrateOptions::default()
        },
    )
}

pub fn migrate_with_config(job: &Path, opts: &MigrateOptions) -> Result<()> {
    let _guard = lock(job)?;
    let mut conn = db(job)?;
    let target = Target::open(&conn)?;
    let result = (|| {
        let already_verified: i64 = conn.query_row(
            "SELECT count(*) FROM entries WHERE state='verified'",
            [],
            |r| r.get(0),
        )?;
        let has_quarantine: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM entries WHERE state='quarantine')",
            [],
            |r| r.get(0),
        )?;
        replay(
            &mut conn,
            &target,
            false,
            opts,
            already_verified > 0,
            has_quarantine,
        )?;
        let _destination_guard = target.lock_files(true)?;
        target.probe_noclobber();
        if already_verified > 0 {
            cleanup_orphaned_partials(&target.root, opts.progress.as_deref());
        }
        replay(
            &mut conn,
            &target,
            true,
            opts,
            already_verified > 0,
            has_quarantine,
        )?;
        if has_quarantine {
            write_quarantine_manifest(&conn, &target)?;
        }
        Ok(())
    })();
    target.record_sync(&conn)?;
    log_outcome(&conn, "migrate", &result)?;
    result
}

fn write_quarantine_manifest(conn: &Connection, target: &Target) -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut stmt = conn.prepare(
        "SELECT e.id,p.path,e.path,e.ordinal,e.error FROM entries e JOIN parts p ON p.id=e.part WHERE e.state='quarantine' ORDER BY e.id",
    )?;
    let mut rows = stmt.query([])?;
    let mut buf = Vec::new();
    while let Some(r) = rows.next()? {
        serde_json::to_writer(
            &mut buf,
            &serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "part": r.get::<_, String>(1)?,
                "path": r.get::<_, String>(2)?,
                "ordinal": r.get::<_, i64>(3)?,
                "reason": r.get::<_, Option<String>>(4)?
            }),
        )?;
        buf.push(b'\n');
    }
    if buf.is_empty() {
        return Ok(());
    }
    let sha = format!("{:x}", Sha256::digest(&buf));
    let rel = format!("Quarantine/quarantine-{}.jsonl", &sha[..12]);
    publish(
        conn,
        target,
        &rel,
        &mut buf.as_slice(),
        buf.len() as u64,
        &sha,
    )
}

fn log_outcome(conn: &Connection, op: &str, result: &Result<()>) -> Result<()> {
    let text = result
        .as_ref()
        .map(|_| "complete".to_owned())
        .unwrap_or_else(|e| format!("{e:#}"));
    SqliteAuditLogger(conn).record(op, &text)
}

fn flush_checkpoint(
    conn: &mut Connection,
    target: &Target,
    dirty_dirs: &mut HashSet<PathBuf>,
    pending_verified: &mut Vec<i64>,
) -> Result<()> {
    if pending_verified.is_empty() {
        return Ok(());
    }
    for dir in dirty_dirs.drain() {
        target.sync_dir(&dir)?;
    }
    target.check()?;
    let tx = conn.transaction()?;
    {
        let mut mark =
            tx.prepare_cached("UPDATE entries SET state='verified',error=NULL WHERE id=?")?;
        for &id in pending_verified.iter() {
            mark.execute([id])?;
        }
    }
    tx.commit()?;
    pending_verified.clear();
    Ok(())
}

struct PlanEntry {
    id: i64,
    kind: String,
    size: u64,
    sha: String,
    output: Option<String>,
    state: String,
}

enum FastPublishOutcome {
    Published(PathBuf),
    NeedsSequential,
}

fn cleanup_orphaned_partials(root: &Path, progress: Option<&ProgressTracker>) {
    let lib_dir = root.join("Library");
    if !lib_dir.is_dir() {
        return;
    }
    let mut removed = 0u64;
    for entry in walkdir::WalkDir::new(&lib_dir)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if name.starts_with(".archiveferry-")
            && name.ends_with(".partial")
            && fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    if removed > 0
        && let Some(p) = progress
    {
        p.log(format!(
            "Cleaned up {removed} orphaned temporary .partial file(s) from previous interrupted run"
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_fast_noclobber(
    target: &Target,
    relative: &str,
    reader: &mut dyn io::Read,
    size: u64,
    sha: &str,
    sync_dir_immediately: bool,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<FastPublishOutcome> {
    if target.is_noclobber_unsupported() {
        return Ok(FastPublishOutcome::NeedsSequential);
    }
    target.check()?;
    let path = paths::output(&target.root, relative, true)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => return Ok(FastPublishOutcome::NeedsSequential),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let parent = path.parent().context("missing output directory")?;
    target.ensure_space(parent, size)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".archiveferry-")
        .suffix(".partial")
        .tempfile_in(parent)
        .context("creating destination staging file")?;
    ensure!(
        content::stream_sha_only(reader, size, &mut temp, max_bytes_per_sec, progress, cancel)?
            == sha,
        "source changed during copy"
    );
    target
        .sync(temp.as_file())
        .context("syncing staged payload")?;
    target.check()?;
    match temp.persist_noclobber(&path) {
        Ok(_) => (),
        Err(e) if crate::exclusive::unsupported(&e.error) => {
            target.mark_noclobber_unsupported();
            if let Some(p) = progress {
                p.sub_bytes(size);
            }
            return Ok(FastPublishOutcome::NeedsSequential);
        }
        Err(e) => return Err(e).context("no-clobber publication failed"),
    }
    if sync_dir_immediately {
        target.sync_dir(parent)?;
    }
    target.check()?;
    check_file(&path, size, sha).context("published transfer verification")?;
    Ok(FastPublishOutcome::Published(parent.to_path_buf()))
}

enum CopyWorkerOutcome {
    Verified {
        id: i64,
        parent_dir: Option<PathBuf>,
        size: u64,
    },
    NeedsSequential(usize),
    Failed {
        id: i64,
        name: String,
        error: String,
    },
    Cancelled,
}

fn replay(
    conn: &mut Connection,
    target: &Target,
    copy: bool,
    opts: &MigrateOptions,
    resuming: bool,
    has_quarantine: bool,
) -> Result<()> {
    let profile = opts.profile;
    let continue_on_error = opts.continue_on_error;
    let max_bps = opts.max_bandwidth_mbps.map(|m| m.saturating_mul(1_000_000));
    let total_planned: i64 = conn.query_row(
        "SELECT count(*) FROM entries WHERE output IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    let total_bytes: i64 = conn.query_row(
        "SELECT coalesce(sum(size),0) FROM entries WHERE output IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    if let Some(ref p) = opts.progress {
        p.reset_done();
        p.set_totals(
            u64::try_from(total_planned).unwrap_or(0),
            u64::try_from(total_bytes).unwrap_or(0),
        );
        if copy {
            p.set_phase("copying-and-verifying");
        } else {
            p.set_phase("preflight-check");
        }
    }
    let mut processed_files: i64 = 0;
    let mut copied_bytes: u64 = 0;
    let started = Instant::now();
    let mut last_report = Instant::now();

    let parts_list: Vec<(i64, String)> = {
        let mut parts = conn.prepare("SELECT id,path FROM parts ORDER BY id")?;
        let mapped = parts.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        mapped.collect::<std::result::Result<Vec<_>, _>>()?
    };

    // Pre-load all planned entries into memory once to avoid O(N) SQLite point SELECTs during I/O.
    let plan_map: HashMap<(i64, String, u64), PlanEntry> = {
        let mut stmt =
            conn.prepare("SELECT id,part,path,ordinal,kind,size,sha,output,state FROM entries")?;
        let mut rows = stmt.query([])?;
        let mut map = HashMap::new();
        while let Some(r) = rows.next()? {
            let part_id: i64 = r.get(1)?;
            let path: String = r.get(2)?;
            let ordinal = u64::try_from(r.get::<_, i64>(3)?)?;
            let size = u64::try_from(r.get::<_, i64>(5)?)?;
            map.insert(
                (part_id, path, ordinal),
                PlanEntry {
                    id: r.get(0)?,
                    kind: r.get(4)?,
                    size,
                    sha: r.get(6)?,
                    output: r.get(7)?,
                    state: r.get(8)?,
                },
            );
        }
        map
    };

    let mut seen: i64 = 0;
    let mut failed_count: usize = 0;
    let mut dirty_dirs: HashSet<PathBuf> = HashSet::new();
    let mut pending_verified: Vec<i64> = Vec::new();
    let batch_size = profile.batch_size();
    let cancel_ref = opts.cancel.as_deref();
    let progress_ref = opts.progress.as_deref();

    // Index all random-access parts (directories & ZIPs) once so both preflight and copy can
    // execute across multiple CPU / I/O worker threads.
    struct IndexedReplayPart {
        part_id: i64,
        indexed: source::IndexedPart,
    }
    let mut indexed_parts: Vec<IndexedReplayPart> = Vec::new();
    let mut sequential_parts: Vec<(i64, String)> = Vec::new();

    for (part_id, path) in parts_list {
        let idx = source::index_random_access_part(Path::new(&path), has_quarantine)
            .with_context(|| format!("source part {part_id}"))?;
        if let Some(indexed) = idx {
            indexed_parts.push(IndexedReplayPart { part_id, indexed });
        } else {
            sequential_parts.push((part_id, path));
        }
    }

    // Validate metadata of every random-access entry against the plan and build active task list.
    struct ActiveTask {
        part_slot: usize,
        entry_idx: usize,
        id: i64,
        size: u64,
        sha: String,
        output: Option<String>,
    }

    let mut active_tasks: Vec<ActiveTask> = Vec::new();
    for (part_slot, rp) in indexed_parts.iter().enumerate() {
        for (entry_idx, entry) in rp.indexed.entries.iter().enumerate() {
            let plan_row = plan_map
                .get(&(rp.part_id, entry.name.clone(), entry.ordinal))
                .context("entry missing from plan; create a new job")?;
            if plan_row.state == "quarantine" {
                seen += 1;
                continue;
            }
            ensure!(
                plan_row.size == entry.size && entry.directory == (plan_row.kind == "directory"),
                "source changed since planning"
            );
            seen += 1;
            if entry.directory {
                continue;
            }
            if resuming
                && plan_row.state == "verified"
                && let Some(ref rel) = plan_row.output
                && destination_matches_fast(&target.root, rel, plan_row.size)
            {
                processed_files += 1;
                if let Some(p) = progress_ref {
                    p.inc_files(1);
                    p.inc_bytes(plan_row.size);
                }
                continue;
            }
            active_tasks.push(ActiveTask {
                part_slot,
                entry_idx,
                id: plan_row.id,
                size: plan_row.size,
                sha: plan_row.sha.clone(),
                output: plan_row.output.clone(),
            });
        }
    }

    // Execute random-access tasks: parallel preflight OR parallel copy + verify.
    if !active_tasks.is_empty() {
        if !copy {
            if opts.fast_preflight {
                if let Some(p) = progress_ref {
                    p.log(format!(
                        "Fast preflight verified metadata for {} source file(s); SHA-256 will be checked on the fly during copy",
                        active_tasks.len()
                    ));
                    p.inc_files(active_tasks.len() as u64);
                }
            } else {
                let workers = if active_tasks.len() < 4 {
                    1
                } else {
                    profile.preflight_workers().min(active_tasks.len())
                };
                if let Some(p) = progress_ref {
                    p.log(format!(
                        "Verifying {} source file(s) with {workers} worker(s)...",
                        active_tasks.len()
                    ));
                }
                let next_idx = AtomicUsize::new(0);
                let abort_flag = AtomicBool::new(false);
                let first_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
                let indexed_ref = &indexed_parts;
                let tasks_ref = &active_tasks;

                thread::scope(|s| {
                    for _ in 0..workers {
                        let next_r = &next_idx;
                        let abort_r = &abort_flag;
                        let err_r = &first_err;
                        s.spawn(move || {
                            let mut handles: Vec<Option<source::WorkerSourceHandle>> =
                                (0..indexed_ref.len()).map(|_| None).collect();
                            loop {
                                if abort_r.load(Ordering::Relaxed)
                                    || cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed))
                                {
                                    break;
                                }
                                let idx = next_r.fetch_add(1, Ordering::Relaxed);
                                if idx >= tasks_ref.len() {
                                    break;
                                }
                                let task = &tasks_ref[idx];
                                let rp = &indexed_ref[task.part_slot];
                                let entry = &rp.indexed.entries[task.entry_idx];
                                if let Some(p) = progress_ref {
                                    p.set_current(&entry.name);
                                }
                                if handles[task.part_slot].is_none() {
                                    match source::WorkerSourceHandle::open(&rp.indexed.kind) {
                                        Ok(h) => handles[task.part_slot] = Some(h),
                                        Err(err) => {
                                            abort_r.store(true, Ordering::Relaxed);
                                            if let Ok(mut g) = err_r.lock()
                                                && g.is_none()
                                            {
                                                *g = Some(format!(
                                                    "source part {}: {err:#}",
                                                    rp.part_id
                                                ));
                                            }
                                            break;
                                        }
                                    }
                                }
                                let handle = handles[task.part_slot].as_ref().unwrap();
                                let effective_cancel = cancel_ref.unwrap_or(abort_r);
                                let res = handle.read_entry(entry, |reader| {
                                    let sha = content::stream_sha_only(
                                        reader,
                                        task.size,
                                        &mut io::sink(),
                                        None,
                                        progress_ref,
                                        Some(effective_cancel),
                                    )?;
                                    ensure!(
                                        sha == task.sha,
                                        "source digest changed; create a fresh plan"
                                    );
                                    Ok(())
                                });
                                match res {
                                    Ok(()) => {
                                        if let Some(p) = progress_ref {
                                            let n = p.inc_files(1);
                                            if n.is_multiple_of(500) {
                                                p.log(format!(
                                                    "Preflight verified {n}/{} files",
                                                    tasks_ref.len()
                                                ));
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        abort_r.store(true, Ordering::Relaxed);
                                        if let Ok(mut g) = err_r.lock()
                                            && g.is_none()
                                        {
                                            *g = Some(format!(
                                                "source part {}: entry {:?}: {err:#}",
                                                rp.part_id, entry.name
                                            ));
                                        }
                                        break;
                                    }
                                }
                            }
                        });
                    }
                });

                if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                    bail!("migration cancelled by user");
                }
                if let Some(msg) = first_err.into_inner().unwrap() {
                    bail!("{msg}");
                }
            }
        } else {
            // Partition copy tasks: unique outputs can copy+verify in parallel on atomic-noclobber
            // mounts; SMB mounts without persist_noclobber use direct exclusive streaming cleanly.
            let mut output_counts: HashMap<&str, usize> = HashMap::new();
            for task in &active_tasks {
                if let Some(ref rel) = task.output {
                    *output_counts.entry(rel.as_str()).or_insert(0) += 1;
                }
            }

            let mut parallel_indices: Vec<usize> = Vec::new();
            let mut sequential_indices: Vec<usize> = Vec::new();
            let allow_parallel = profile.copy_workers() > 1
                && max_bps.is_none()
                && !target.is_noclobber_unsupported();

            for (idx, task) in active_tasks.iter().enumerate() {
                let Some(ref rel) = task.output else {
                    sequential_indices.push(idx);
                    continue;
                };
                let unique = output_counts.get(rel.as_str()).copied().unwrap_or(0) == 1;
                if allow_parallel && unique {
                    parallel_indices.push(idx);
                } else {
                    sequential_indices.push(idx);
                }
            }

            let workers = if parallel_indices.len() < 4 {
                1
            } else {
                profile.copy_workers().min(parallel_indices.len())
            };

            if workers > 1 {
                if let Some(p) = progress_ref {
                    p.log(format!(
                        "Copying & verifying {} file(s) with {workers} parallel worker(s)...",
                        parallel_indices.len()
                    ));
                }
                let next_pos = AtomicUsize::new(0);
                let abort_flag = AtomicBool::new(false);
                let (tx_chan, rx_chan) = mpsc::sync_channel::<CopyWorkerOutcome>(256);
                let indexed_ref = &indexed_parts;
                let tasks_ref = &active_tasks;
                let par_ref = &parallel_indices;
                let per_file_sync = profile.per_file_dir_sync();
                let mut fatal_err: Option<anyhow::Error> = None;

                thread::scope(|s| {
                    for _ in 0..workers {
                        let tx_w = tx_chan.clone();
                        let next_r = &next_pos;
                        let abort_r = &abort_flag;
                        s.spawn(move || {
                            let mut handles: Vec<Option<source::WorkerSourceHandle>> =
                                (0..indexed_ref.len()).map(|_| None).collect();
                            loop {
                                if abort_r.load(Ordering::Relaxed)
                                    || cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed))
                                {
                                    let _ = tx_w.send(CopyWorkerOutcome::Cancelled);
                                    break;
                                }
                                let pos = next_r.fetch_add(1, Ordering::Relaxed);
                                if pos >= par_ref.len() {
                                    break;
                                }
                                let task_idx = par_ref[pos];
                                let task = &tasks_ref[task_idx];
                                let rp = &indexed_ref[task.part_slot];
                                let entry = &rp.indexed.entries[task.entry_idx];
                                let relative = task.output.as_deref().unwrap();
                                if let Some(p) = progress_ref {
                                    p.set_current(&entry.name);
                                }
                                if handles[task.part_slot].is_none() {
                                    match source::WorkerSourceHandle::open(&rp.indexed.kind) {
                                        Ok(h) => handles[task.part_slot] = Some(h),
                                        Err(err) => {
                                            let _ = tx_w.send(CopyWorkerOutcome::Failed {
                                                id: task.id,
                                                name: entry.name.clone(),
                                                error: format!("{err:#}"),
                                            });
                                            if !continue_on_error {
                                                abort_r.store(true, Ordering::Relaxed);
                                                break;
                                            }
                                            continue;
                                        }
                                    }
                                }
                                let handle = handles[task.part_slot].as_ref().unwrap();
                                let effective_cancel = cancel_ref.unwrap_or(abort_r);
                                let outcome = handle.read_entry(entry, |reader| {
                                    publish_fast_noclobber(
                                        target,
                                        relative,
                                        reader,
                                        task.size,
                                        &task.sha,
                                        per_file_sync,
                                        None,
                                        progress_ref,
                                        Some(effective_cancel),
                                    )
                                });
                                let msg = match outcome {
                                    Ok(FastPublishOutcome::Published(parent_dir)) => {
                                        CopyWorkerOutcome::Verified {
                                            id: task.id,
                                            parent_dir: (!per_file_sync).then_some(parent_dir),
                                            size: task.size,
                                        }
                                    }
                                    Ok(FastPublishOutcome::NeedsSequential) => {
                                        CopyWorkerOutcome::NeedsSequential(task_idx)
                                    }
                                    Err(err) => {
                                        if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                                            CopyWorkerOutcome::Cancelled
                                        } else {
                                            if !continue_on_error {
                                                abort_r.store(true, Ordering::Relaxed);
                                            }
                                            CopyWorkerOutcome::Failed {
                                                id: task.id,
                                                name: entry.name.clone(),
                                                error: format!("{err:#}"),
                                            }
                                        }
                                    }
                                };
                                let is_stop = matches!(msg, CopyWorkerOutcome::Cancelled)
                                    || (!continue_on_error
                                        && matches!(msg, CopyWorkerOutcome::Failed { .. }));
                                if tx_w.send(msg).is_err() || is_stop {
                                    break;
                                }
                            }
                        });
                    }
                    drop(tx_chan);

                    for outcome in rx_chan {
                        match outcome {
                            CopyWorkerOutcome::Verified {
                                id,
                                parent_dir,
                                size,
                            } => {
                                if let Some(dir) = parent_dir {
                                    dirty_dirs.insert(dir);
                                }
                                pending_verified.push(id);
                                processed_files += 1;
                                copied_bytes += size;
                                if let Some(p) = progress_ref {
                                    let n = p.inc_files(1);
                                    if n.is_multiple_of(200) {
                                        p.log(format!(
                                            "Copied & verified {n}/{total_planned} files"
                                        ));
                                    }
                                }
                                if pending_verified.len() >= batch_size
                                    && let Err(e) = flush_checkpoint(
                                        conn,
                                        target,
                                        &mut dirty_dirs,
                                        &mut pending_verified,
                                    )
                                {
                                    abort_flag.store(true, Ordering::Relaxed);
                                    fatal_err = Some(e);
                                    break;
                                }
                                if opts.progress_stderr
                                    && (last_report.elapsed().as_millis() >= 500
                                        || processed_files == total_planned)
                                {
                                    let secs = started.elapsed().as_secs_f64().max(0.001);
                                    let mb_s = (copied_bytes as f64 / 1_000_000.0) / secs;
                                    eprintln!(
                                        "[archiveferry] migrated {processed_files}/{total_planned} files ({mb_s:.2} MB/s)"
                                    );
                                    last_report = Instant::now();
                                }
                            }
                            CopyWorkerOutcome::NeedsSequential(task_idx) => {
                                sequential_indices.push(task_idx);
                            }
                            CopyWorkerOutcome::Failed { id, name, error } => {
                                let _ = flush_checkpoint(
                                    conn,
                                    target,
                                    &mut dirty_dirs,
                                    &mut pending_verified,
                                );
                                let _ = conn.execute(
                                    "UPDATE entries SET state='failed',error=? WHERE id=?",
                                    params![error, id],
                                );
                                failed_count += 1;
                                if let Some(p) = progress_ref {
                                    p.log(format!("Error on {name}: {error}"));
                                }
                                if !continue_on_error {
                                    abort_flag.store(true, Ordering::Relaxed);
                                    fatal_err = Some(anyhow::anyhow!("{error}"));
                                    break;
                                }
                            }
                            CopyWorkerOutcome::Cancelled => {
                                abort_flag.store(true, Ordering::Relaxed);
                                if fatal_err.is_none()
                                    && cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed))
                                {
                                    fatal_err =
                                        Some(anyhow::anyhow!("migration cancelled by user"));
                                }
                                break;
                            }
                        }
                    }
                });

                if let Some(err) = fatal_err {
                    let _ = flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified);
                    return Err(err);
                }
            } else {
                sequential_indices.extend(parallel_indices);
            }

            // Flush any parallel batch before running sequential / fallback / consolidated tail.
            flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified)?;

            if !sequential_indices.is_empty() {
                let mut handles: Vec<Option<source::WorkerSourceHandle>> =
                    (0..indexed_parts.len()).map(|_| None).collect();
                for task_idx in sequential_indices {
                    if cancel_ref.is_some_and(|f| f.load(Ordering::Relaxed)) {
                        let _ =
                            flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified);
                        bail!("migration cancelled by user");
                    }
                    let task = &active_tasks[task_idx];
                    let rp = &indexed_parts[task.part_slot];
                    let entry = &rp.indexed.entries[task.entry_idx];
                    if let Some(p) = progress_ref {
                        p.set_current(&entry.name);
                    }
                    if handles[task.part_slot].is_none() {
                        handles[task.part_slot] =
                            Some(source::WorkerSourceHandle::open(&rp.indexed.kind)?);
                    }
                    let handle = handles[task.part_slot].as_ref().unwrap();
                    let step_res = handle.read_entry(entry, |reader| {
                        if let Some(ref relative) = task.output {
                            let pub_result = publish_internal(
                                conn,
                                target,
                                relative,
                                reader,
                                task.size,
                                &task.sha,
                                profile.per_file_dir_sync(),
                                max_bps,
                                progress_ref,
                                cancel_ref,
                            );
                            match pub_result {
                                Ok(Some(parent_dir)) => {
                                    dirty_dirs.insert(parent_dir);
                                    pending_verified.push(task.id);
                                    processed_files += 1;
                                    copied_bytes += task.size;
                                    if let Some(p) = progress_ref {
                                        let n = p.inc_files(1);
                                        if n.is_multiple_of(200) {
                                            p.log(format!(
                                                "Copied & verified {n}/{total_planned} files"
                                            ));
                                        }
                                    }
                                    if pending_verified.len() >= batch_size {
                                        flush_checkpoint(
                                            conn,
                                            target,
                                            &mut dirty_dirs,
                                            &mut pending_verified,
                                        )?;
                                    }
                                }
                                Ok(None) => {
                                    pending_verified.push(task.id);
                                    processed_files += 1;
                                    if let Some(p) = progress_ref {
                                        p.inc_files(1);
                                        p.inc_bytes(task.size);
                                    }
                                    if pending_verified.len() >= batch_size {
                                        flush_checkpoint(
                                            conn,
                                            target,
                                            &mut dirty_dirs,
                                            &mut pending_verified,
                                        )?;
                                    }
                                }
                                Err(err) => {
                                    let _ = flush_checkpoint(
                                        conn,
                                        target,
                                        &mut dirty_dirs,
                                        &mut pending_verified,
                                    );
                                    conn.execute(
                                        "UPDATE entries SET state='failed',error=? WHERE id=?",
                                        params![format!("{err:#}"), task.id],
                                    )?;
                                    failed_count += 1;
                                    if let Some(p) = progress_ref {
                                        p.log(format!("Error on {}: {err:#}", entry.name));
                                    }
                                    if continue_on_error {
                                        return Ok(());
                                    }
                                    return Err(err);
                                }
                            }
                        } else {
                            ensure!(
                                content::stream_sha_only(
                                    reader,
                                    task.size,
                                    &mut io::sink(),
                                    None,
                                    progress_ref,
                                    cancel_ref,
                                )? == task.sha,
                                "source digest changed; create a fresh plan"
                            );
                            if let Some(p) = progress_ref {
                                p.inc_files(1);
                            }
                        }
                        Ok(())
                    });
                    if let Err(err) = step_res {
                        let _ =
                            flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified);
                        return Err(err).with_context(|| format!("source part {}", rp.part_id));
                    }
                }
            }
        }
    }

    // Sequential streaming path for `.tgz` / `.tar.gz` parts.
    for (part_id, path) in sequential_parts {
        let mut on_q = |_name: &str, _ord: u64, _reason: &str| -> Result<()> { Ok(()) };
        let mut visitor = |e: source::Entry<'_>,
                           open: &mut source::ReaderOpener<'_>|
         -> Result<()> {
            if cancel_ref.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                let _ = flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified);
                bail!("migration cancelled by user");
            }
            let plan_row = plan_map
                .get(&(part_id, e.name.to_owned(), e.ordinal))
                .context("entry missing from plan; create a new job")?;
            if plan_row.state == "quarantine" {
                seen += 1;
                return Ok(());
            }
            let expected_size = plan_row.size;
            ensure!(
                expected_size == e.size && e.directory == (plan_row.kind == "directory"),
                "source changed since planning"
            );
            seen += 1;

            if e.directory {
                return Ok(());
            }

            if resuming
                && plan_row.state == "verified"
                && let Some(ref rel) = plan_row.output
                && destination_matches_fast(&target.root, rel, expected_size)
            {
                processed_files += 1;
                if let Some(p) = progress_ref {
                    p.inc_files(1);
                    p.inc_bytes(expected_size);
                }
                return Ok(());
            }

            if let Some(p) = progress_ref {
                p.set_current(e.name);
            }

            open(&mut |reader| {
                if copy && let Some(ref relative) = plan_row.output {
                    let pub_result = publish_internal(
                        conn,
                        target,
                        relative,
                        reader,
                        expected_size,
                        &plan_row.sha,
                        profile.per_file_dir_sync(),
                        max_bps,
                        progress_ref,
                        cancel_ref,
                    );
                    match pub_result {
                        Ok(Some(parent_dir)) => {
                            dirty_dirs.insert(parent_dir);
                            pending_verified.push(plan_row.id);
                            processed_files += 1;
                            copied_bytes += expected_size;
                            if let Some(p) = progress_ref {
                                let n = p.inc_files(1);
                                if n.is_multiple_of(200) {
                                    p.log(format!("Copied & verified {n}/{total_planned} files"));
                                }
                            }
                            if pending_verified.len() >= batch_size {
                                flush_checkpoint(
                                    conn,
                                    target,
                                    &mut dirty_dirs,
                                    &mut pending_verified,
                                )?;
                            }
                        }
                        Ok(None) => {
                            pending_verified.push(plan_row.id);
                            processed_files += 1;
                            if let Some(p) = progress_ref {
                                p.inc_files(1);
                                p.inc_bytes(expected_size);
                            }
                            if pending_verified.len() >= batch_size {
                                flush_checkpoint(
                                    conn,
                                    target,
                                    &mut dirty_dirs,
                                    &mut pending_verified,
                                )?;
                            }
                        }
                        Err(err) => {
                            let _ = flush_checkpoint(
                                conn,
                                target,
                                &mut dirty_dirs,
                                &mut pending_verified,
                            );
                            conn.execute(
                                "UPDATE entries SET state='failed',error=? WHERE id=?",
                                params![format!("{err:#}"), plan_row.id],
                            )?;
                            failed_count += 1;
                            if let Some(p) = progress_ref {
                                p.log(format!("Error on {}: {err:#}", e.name));
                            }
                            if continue_on_error {
                                return Ok(());
                            }
                            return Err(err);
                        }
                    }
                    if opts.progress_stderr
                        && (last_report.elapsed().as_millis() >= 500
                            || processed_files == total_planned)
                    {
                        let secs = started.elapsed().as_secs_f64().max(0.001);
                        let mb_s = (copied_bytes as f64 / 1_000_000.0) / secs;
                        eprintln!(
                            "[archiveferry] migrated {processed_files}/{total_planned} files ({mb_s:.2} MB/s)"
                        );
                        last_report = Instant::now();
                    }
                } else {
                    ensure!(
                        content::stream_sha_only(
                            reader,
                            expected_size,
                            &mut io::sink(),
                            None,
                            progress_ref,
                            cancel_ref,
                        )? == plan_row.sha,
                        "source digest changed; create a fresh plan"
                    );
                    if let Some(p) = progress_ref {
                        p.inc_files(1);
                    }
                }
                Ok(())
            })
        };

        let part_result = if has_quarantine {
            source::visit_quarantining_lazy(Path::new(&path), &mut on_q, &mut visitor)
        } else {
            source::visit_lazy(Path::new(&path), &mut visitor)
        }
        .with_context(|| format!("source part {part_id}"));

        if let Err(err) = part_result {
            let _ = flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified);
            return Err(err);
        }
    }

    flush_checkpoint(conn, target, &mut dirty_dirs, &mut pending_verified)?;
    let expected_count: i64 = if has_quarantine {
        conn.query_row(
            "SELECT count(*) FROM entries WHERE state <> 'quarantine'",
            [],
            |r| r.get(0),
        )?
    } else {
        conn.query_row("SELECT count(*) FROM entries", [], |r| r.get(0))?
    };
    ensure!(
        seen == expected_count,
        "source inventory changed; expected {expected_count}, found {seen}"
    );
    target.check()?;
    if failed_count > 0 {
        bail!("{failed_count} entries failed during migration; inspect report for partial results");
    }
    Ok(())
}

pub(crate) fn publish(
    conn: &Connection,
    target: &Target,
    relative: &str,
    reader: &mut dyn io::Read,
    size: u64,
    sha: &str,
) -> Result<()> {
    publish_internal(
        conn, target, relative, reader, size, sha, true, None, None, None,
    )?;
    Ok(())
}

/// Publish one output file safely using staged verification and no-clobber rename
/// (with journaled exclusive-copy fallback on SMB mounts without no-clobber rename).
///
/// Returns `Ok(Some(parent_dir))` when a new file was written and its parent directory
/// should be synced before checkpointing, or `Ok(None)` if an identical file was already present.
#[allow(clippy::too_many_arguments)]
fn publish_internal(
    conn: &Connection,
    target: &Target,
    relative: &str,
    reader: &mut dyn io::Read,
    size: u64,
    sha: &str,
    sync_dir_immediately: bool,
    max_bytes_per_sec: Option<u64>,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<Option<PathBuf>> {
    target.check()?;
    let path = paths::output(&target.root, relative, true)?;
    let owned = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(meta.is_file(), "existing output is not regular");
            if check_file(&path, size, sha).is_ok() {
                ensure!(
                    content::stream_sha_only(reader, size, &mut io::sink(), None, None, cancel)?
                        == sha,
                    "source changed during replay"
                );
                crate::exclusive::finish(conn, relative)?;
                return Ok(None);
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
    target.ensure_space(parent, size)?;
    // Fast direct exclusive streaming on mounts without atomic persist_noclobber (e.g. macOS SMB):
    // streams once directly into the O_CREAT|O_EXCL destination file instead of uploading to a
    // .partial and then copying SMB-to-SMB.
    if owned.is_none() && target.is_noclobber_unsupported() {
        crate::exclusive::publish_direct_stream(
            conn,
            target,
            relative,
            &path,
            reader,
            size,
            sha,
            max_bytes_per_sec,
            progress,
            cancel,
        )?;
        if sync_dir_immediately {
            target.sync_dir(parent)?;
        }
        target.check()?;
        check_file(&path, size, sha).context("published transfer verification")?;
        crate::exclusive::finish(conn, relative)?;
        return Ok(if sync_dir_immediately {
            None
        } else {
            Some(parent.to_path_buf())
        });
    }
    let mut temp = tempfile::Builder::new()
        .prefix(".archiveferry-")
        .suffix(".partial")
        .tempfile_in(parent)
        .context("creating destination staging file")?;
    ensure!(
        content::stream_sha_only(reader, size, &mut temp, max_bytes_per_sec, progress, cancel)?
            == sha,
        "source changed during copy"
    );
    target
        .sync(temp.as_file())
        .context("syncing staged payload")?;
    target.check()?;
    let exclusive_copy = |staged: &Path, receipt: Option<&str>| {
        check_file(staged, size, sha).context("staged transfer verification")?;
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
                target.mark_noclobber_unsupported();
                exclusive_copy(e.file.path(), None)?
            }
            Err(e) => return Err(e).context("no-clobber publication failed"),
        }
    }
    if sync_dir_immediately {
        target.sync_dir(parent)?;
    }
    target.check()?;
    check_file(&path, size, sha).context("published transfer verification")?;
    crate::exclusive::finish(conn, relative)?;
    Ok(if sync_dir_immediately {
        None
    } else {
        Some(parent.to_path_buf())
    })
}

pub fn verify(job: &Path) -> Result<()> {
    verify_with_workers(job, 1)
}

/// Independently verify all planned destination files using a bounded pool of worker threads.
pub fn verify_with_workers(job: &Path, workers: usize) -> Result<()> {
    verify_with_progress(job, workers, None, None)
}

/// Progress- and cancellation-aware variant of `verify_with_workers` for Desktop/Web UIs.
pub fn verify_with_progress(
    job: &Path,
    workers: usize,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let _guard = lock(job)?;
    let mut conn = db(job)?;
    let target = Target::open(&conn)?;
    let _destination_guard = target.lock_files(false)?;
    let workers = workers.clamp(1, 8);
    let result = verify_entries(&mut conn, &target, workers, progress, cancel);
    log_outcome(&conn, "verify", &result)?;
    result
}

fn verify_entries(
    conn: &mut Connection,
    target: &Target,
    workers: usize,
    progress: Option<&ProgressTracker>,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let rows_data: Vec<(i64, String, u64, String)> = {
        let mut stmt =
            conn.prepare("SELECT id,output,size,sha FROM entries WHERE output IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push((
                row.get(0)?,
                row.get(1)?,
                u64::try_from(row.get::<_, i64>(2)?)?,
                row.get(3)?,
            ));
        }
        out
    };

    let total_files = rows_data.len() as u64;
    let total_bytes: u64 = rows_data.iter().map(|r| r.2).sum();
    if let Some(p) = progress {
        p.reset_done();
        p.set_totals(total_files, total_bytes);
        p.set_phase("verifying");
        p.log(format!(
            "Independently verifying {total_files} destination file(s) with {workers} worker(s)..."
        ));
    }

    target.check()?;
    let mut updates: Vec<(i64, &'static str, Option<String>)> = Vec::with_capacity(rows_data.len());
    let mut failures = 0usize;

    if workers <= 1 || rows_data.len() < 16 {
        for (id, relative, size, sha) in rows_data {
            if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
                bail!("verification cancelled by user");
            }
            if let Some(p) = progress {
                p.set_current(&relative);
            }
            target.check()?;
            let result = paths::output(&target.root, &relative, false).and_then(|p| {
                let m = fs::symlink_metadata(&p)?;
                ensure!(
                    m.is_file() && m.len() == size,
                    "unexpected destination type or length"
                );
                let got = content::stream_sha_only(
                    &mut File::open(&p)?,
                    size,
                    &mut io::sink(),
                    None,
                    progress,
                    cancel,
                )?;
                ensure!(got == sha, "SHA-256 mismatch");
                Ok(())
            });
            let error = result.err().map(|e| format!("{e:#}"));
            let state = if error.is_some() {
                failures += 1;
                "failed"
            } else {
                "verified"
            };
            if let Some(p) = progress {
                let n = p.inc_files(1);
                if n.is_multiple_of(500) {
                    p.log(format!("Verified {n}/{total_files} files"));
                }
            }
            updates.push((id, state, error));
        }
    } else {
        let root = &target.root;
        let chunk_size = rows_data.len().div_ceil(workers);
        let chunk_results: Vec<Vec<(i64, &'static str, Option<String>)>> = thread::scope(|s| {
            let mut handles = Vec::new();
            for chunk in rows_data.chunks(chunk_size) {
                handles.push(s.spawn(move || {
                    let mut local = Vec::with_capacity(chunk.len());
                    for (id, relative, size, sha) in chunk {
                        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
                            break;
                        }
                        if let Some(p) = progress {
                            p.set_current(relative);
                        }
                        let res = paths::output(root, relative, false).and_then(|p| {
                            let m = fs::symlink_metadata(&p)?;
                            ensure!(
                                m.is_file() && m.len() == *size,
                                "unexpected destination type or length"
                            );
                            let got = content::stream_sha_only(
                                &mut File::open(&p)?,
                                *size,
                                &mut io::sink(),
                                None,
                                progress,
                                cancel,
                            )?;
                            ensure!(got == *sha, "SHA-256 mismatch");
                            Ok(())
                        });
                        let err = res.err().map(|e| format!("{e:#}"));
                        let state = if err.is_some() { "failed" } else { "verified" };
                        if let Some(p) = progress {
                            let n = p.inc_files(1);
                            if n.is_multiple_of(500) {
                                p.log(format!("Verified {n}/{total_files} files"));
                            }
                        }
                        local.push((*id, state, err));
                    }
                    local
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().expect("verify worker panicked"))
                .collect()
        });
        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
            bail!("verification cancelled by user");
        }
        for chunk in chunk_results {
            for item in chunk {
                if item.2.is_some() {
                    failures += 1;
                }
                updates.push(item);
            }
        }
    }

    target.check()?;
    let tx = conn.transaction()?;
    {
        let mut update = tx.prepare("UPDATE entries SET state=?,error=? WHERE id=?")?;
        for (id, state, error) in updates {
            update.execute(params![state, error, id])?;
        }
    }
    tx.commit()?;

    target.check()?;
    failures += crate::restore::verify_derivatives(conn, target)?;
    if failures > 0 {
        bail!("{failures} outputs failed verification; inspect report")
    }
    Ok(())
}
