//! Incremental migration diffing and cross-job output reuse.
//!
//! Detects new, unchanged, moved/renamed, modified and source-disappeared entries between
//! two jobs for the same account without ever automatically deleting destination files.

use crate::db;
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Debug, Clone)]
struct SnapEntry {
    id: i64,
    path: String,
    kind: String,
    size: i64,
    sha: String,
    output: Option<String>,
}

fn load_entries(conn: &Connection) -> Result<(String, Vec<SnapEntry>)> {
    let account: String = conn.query_row("SELECT account FROM job", [], |r| r.get(0))?;
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT id,path,kind,size,sha,output FROM entries WHERE kind <> 'directory' ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        out.push(SnapEntry {
            id: r.get(0)?,
            path: r.get(1)?,
            kind: r.get(2)?,
            size: r.get(3)?,
            sha: r.get(4)?,
            output: r.get(5)?,
        });
    }
    Ok((account, out))
}

/// Compare two jobs (previous vs current) to classify incremental deltas.
/// Never deletes destination files for entries missing in the newer export.
pub fn diff_jobs(previous_job: &Path, current_job: &Path) -> Result<Value> {
    let prev_conn = db(previous_job)?;
    let curr_conn = db(current_job)?;
    let (prev_account, prev_entries) = load_entries(&prev_conn)?;
    let (curr_account, curr_entries) = load_entries(&curr_conn)?;
    ensure!(
        prev_account == curr_account,
        "cannot diff jobs from different accounts ({prev_account:?} vs {curr_account:?})"
    );

    let mut prev_by_path: HashMap<&str, Vec<&SnapEntry>> = HashMap::new();
    let mut prev_by_sha: HashMap<(&str, i64), Vec<&SnapEntry>> = HashMap::new();
    for e in &prev_entries {
        prev_by_path.entry(e.path.as_str()).or_default().push(e);
        prev_by_sha
            .entry((e.sha.as_str(), e.size))
            .or_default()
            .push(e);
    }

    let mut matched_prev_ids: HashSet<i64> = HashSet::new();
    let mut unchanged = Vec::new();
    let mut moved = Vec::new();
    let mut modified = Vec::new();
    let mut added = Vec::new();

    for curr in &curr_entries {
        if let Some(prevs) = prev_by_path.get(curr.path.as_str()) {
            if let Some(exact) = prevs
                .iter()
                .find(|p| p.sha == curr.sha && p.size == curr.size)
            {
                matched_prev_ids.insert(exact.id);
                unchanged.push(json!({"id": curr.id, "previous_id": exact.id, "path": curr.path, "sha256": curr.sha}));
            } else {
                let prev_ref = prevs[0];
                matched_prev_ids.insert(prev_ref.id);
                modified.push(json!({
                    "id": curr.id,
                    "previous_id": prev_ref.id,
                    "path": curr.path,
                    "previous_sha256": prev_ref.sha,
                    "current_sha256": curr.sha
                }));
            }
        } else if let Some(by_hash) = prev_by_sha.get(&(curr.sha.as_str(), curr.size)) {
            let prev_ref = by_hash[0];
            matched_prev_ids.insert(prev_ref.id);
            moved.push(json!({
                "id": curr.id,
                "previous_id": prev_ref.id,
                "previous_path": prev_ref.path,
                "current_path": curr.path,
                "sha256": curr.sha,
                "previous_output": prev_ref.output
            }));
        } else {
            added.push(json!({"id": curr.id, "path": curr.path, "kind": curr.kind, "bytes": curr.size, "sha256": curr.sha}));
        }
    }

    let disappeared: Vec<Value> = prev_entries
        .iter()
        .filter(|p| !matched_prev_ids.contains(&p.id))
        .map(|p| {
            json!({
                "previous_id": p.id,
                "path": p.path,
                "output": p.output,
                "sha256": p.sha,
                "destination_action": "retained-never-auto-deleted"
            })
        })
        .collect();

    Ok(json!({
        "account": curr_account,
        "auto_deletions_performed": false,
        "counts": {
            "unchanged": unchanged.len(),
            "moved_or_renamed": moved.len(),
            "modified": modified.len(),
            "new": added.len(),
            "disappeared_from_source": disappeared.len()
        },
        "new": added,
        "modified": modified,
        "moved_or_renamed": moved,
        "disappeared_from_source": disappeared
    }))
}

/// Reuse verified destination outputs from a previous job for identical `(sha, size, kind)` entries
/// within the same account and destination identity so incremental exports avoid duplicating files.
pub(crate) fn apply_previous_job_reuse(
    conn: &Connection,
    previous_job: &Path,
    account: &str,
    dest_identity: &str,
) -> Result<usize> {
    let prev_conn = db(previous_job)?;
    let (prev_account, prev_identity, prev_ready): (String, String, bool) =
        prev_conn.query_row("SELECT account,identity,ready FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    ensure!(prev_ready, "previous job plan is incomplete");
    ensure!(
        prev_account == account,
        "previous job account ({prev_account:?}) differs from current ({account:?})"
    );
    ensure!(
        prev_identity == dest_identity,
        "previous job targets a different destination"
    );

    let mut verified_outputs: HashMap<(String, i64, String), String> = HashMap::new();
    {
        let mut stmt = prev_conn.prepare(
            "SELECT sha,size,kind,output FROM entries WHERE state='verified' AND output IS NOT NULL ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let key = (
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            );
            verified_outputs
                .entry(key)
                .or_insert(r.get::<_, String>(3)?);
        }
    }

    let mut curr_rows: Vec<(i64, String, i64, String)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id,sha,size,kind FROM entries WHERE output IS NOT NULL AND state='pending' ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            curr_rows.push((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
        }
    }

    let mut reused = 0usize;
    let mut update = conn.prepare("UPDATE entries SET output=? WHERE id=?")?;
    for (id, sha, size, kind) in curr_rows {
        if let Some(prev_output) = verified_outputs.get(&(sha, size, kind)) {
            update.execute(params![prev_output, id])?;
            reused += 1;
        }
    }

    conn.execute(
        "INSERT INTO events(operation,detail) VALUES('incremental-reuse',?)",
        [json!({
            "previous_job": previous_job.to_string_lossy(),
            "reused_outputs": reused
        })
        .to_string()],
    )?;
    Ok(reused)
}
