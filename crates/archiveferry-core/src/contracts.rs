//! Internal engine contracts decoupled from any single provider or storage backend.
//!
//! Each adapter declares explicit capabilities so planners, executors and verifiers
//! never assume unsupported guarantees (such as atomic no-clobber rename or F_FULLFSYNC).

use anyhow::Result;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;

/// Capabilities declared by a source adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCapabilities {
    pub id: &'static str,
    pub read_only: bool,
    pub supports_random_access: bool,
    pub preserves_internal_paths: bool,
}

/// Capabilities and durability guarantees declared by a destination adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationCapabilities {
    pub id: &'static str,
    pub supports_atomic_noclobber: bool,
    pub supports_directory_lock: bool,
    pub supports_full_fsync: bool,
    pub verifies_mount_identity: bool,
}

/// Normalized entry yielded by a `SourceAdapter` during inventory or transfer.
#[derive(Debug, Clone)]
pub struct SourceEntry<'a> {
    pub name: &'a str,
    pub ordinal: u64,
    pub size: u64,
    pub directory: bool,
}

pub type EntryVisitor<'a> = dyn FnMut(SourceEntry<'_>, &mut dyn Read) -> Result<()> + 'a;

/// Read-only provider of immutable source entries (directories, archives, or future remotes).
pub trait SourceAdapter {
    fn capabilities(&self) -> SourceCapabilities;
    fn visit(&self, root: &Path, visitor: &mut EntryVisitor<'_>) -> Result<()>;
}

/// Destination backend responsible for mount-identity verification and safe file publication.
pub trait DestinationAdapter {
    fn capabilities(&self) -> DestinationCapabilities;
    fn check_identity(&self) -> Result<()>;
    fn verify_file(&self, relative: &str, size: u64, expected_sha256: &str) -> Result<()>;
}

/// Normalized metadata extracted from a provider sidecar without coupling core logic to raw JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedSidecar {
    pub kind: &'static str,
    pub target: Option<String>,
    pub title: Option<String>,
    pub captured_epoch_utc: Option<i64>,
}

/// Extracts normalized metadata records from raw auxiliary/sidecar bytes.
pub trait MetadataProvider {
    fn id(&self) -> &'static str;
    fn parse_sidecar(&self, path: &str, data: &[u8]) -> NormalizedSidecar;
}

/// Outcome of reconciling sidecars to media entries within a job scope.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconciliationSummary {
    pub exact: usize,
    pub unicode_normalized: usize,
    pub takeout_heuristic: usize,
    pub ambiguous: usize,
    pub title_conflict: usize,
    pub orphan: usize,
}

/// Deterministic, indexed reconciler connecting sidecars to logical media entries.
pub trait MetadataReconciler {
    fn version(&self) -> &'static str;
    fn reconcile(&self, conn: &rusqlite::Connection) -> Result<ReconciliationSummary>;
}

/// Media format classification and optional audiovisual stream inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInspection {
    pub category: &'static str,
    pub detected_by_signature: bool,
    pub zero_byte: bool,
    pub probe_streams: Option<Value>,
}

pub trait MediaInspector {
    fn classify(&self, path: &str, prefix: &[u8], size: u64) -> MediaInspection;
    fn probe_file(&self, path: &Path) -> Result<Option<Value>>;
}

/// Independent cryptographic verification of stored outputs.
pub trait IntegrityVerifier {
    fn verify_stream(
        &self,
        input: &mut dyn Read,
        expected_size: u64,
        out: &mut dyn Write,
        expected_sha256: &str,
    ) -> Result<()>;
}

/// Append-only audit log for migration, verification and manual resolution events.
pub trait AuditLogger {
    fn record(&self, operation: &str, detail: &str) -> Result<()>;
}
