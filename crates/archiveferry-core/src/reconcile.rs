//! Indexed, deterministic sidecar reconciliation and collision-safe library layout.
//!
//! Operates strictly within one export/account and never crosses directories to borrow a sidecar.
//! Ambiguous or title-conflicting candidates are never auto-applied.

use crate::{
    contracts::{MetadataReconciler, ReconciliationSummary},
    metadata::{normalize_nfc, safe_filename, safe_relative_dir},
};
use anyhow::Result;
use rusqlite::{Connection, params};
use std::collections::HashMap;

const SUPPLEMENTAL_SUFFIX: &str = ".supplemental-metadata";

/// Organization layout template for migrated media files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutTemplate {
    /// `Library/{YYYY}/{MM}/{filename}` (default)
    #[default]
    YearMonth,
    /// `Library/{YYYY}/{MM}/{DD}/{filename}`
    YearMonthDay,
    /// `Library/Original/{sanitized_source_dir}/{filename}`
    OriginalPath,
}

impl LayoutTemplate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::YearMonth => "year-month",
            Self::YearMonthDay => "year-month-day",
            Self::OriginalPath => "original-path",
        }
    }
}

pub struct TakeoutMetadataReconciler;

impl MetadataReconciler for TakeoutMetadataReconciler {
    fn version(&self) -> &'static str {
        "takeout-indexed-v2"
    }

    fn reconcile(&self, conn: &Connection) -> Result<ReconciliationSummary> {
        reconcile_entries(conn)
    }
}

#[derive(Clone)]
struct MediaRow {
    id: i64,
    dir: String,
    base: String,
    dir_nfc: String,
    base_nfc: String,
}

#[derive(Clone)]
struct SidecarRow {
    id: i64,
    dir: String,
    base: String,
    dir_nfc: String,
    base_nfc: String,
    target: Option<String>,
    title: Option<String>,
}

fn split_dir_base(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((d, b)) => (d, b),
        None => ("", path),
    }
}

/// Parse a Takeout sidecar basename into `(stripped_stem, optional_collision_number, had_supplemental_prefix)`.
///
/// Examples:
/// - `photo.jpg.supplemental-metadata.json` -> `("photo.jpg", None, true)`
/// - `photo.jpg.supplemental-meta.json` -> `("photo.jpg", None, true)`
/// - `photo.jpg.suppl(1).json` -> `("photo.jpg", Some("1"), true)`
/// - `photo.jpg(1).json` -> `("photo.jpg", Some("1"), false)`
/// - `photo.jpg.json` -> `("photo.jpg", None, false)`
pub(crate) fn parse_takeout_sidecar_name(base: &str) -> Option<(String, Option<String>, bool)> {
    let without_json = base.strip_suffix(".json")?;
    let (before_num, collision_num) = strip_trailing_paren_number(without_json);

    // Strip any valid prefix of ".supplemental-metadata" (including a trailing dot right before .json).
    let (stem, had_supplemental) = strip_supplemental_prefix(before_num);
    if stem.is_empty() {
        return None;
    }
    Some((stem.to_owned(), collision_num, had_supplemental))
}

fn strip_trailing_paren_number(s: &str) -> (&str, Option<String>) {
    if let Some(without_close) = s.strip_suffix(')')
        && let Some((prefix, digits)) = without_close.rsplit_once('(')
        && !digits.is_empty()
        && digits.len() <= 4
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return (prefix, Some(digits.to_owned()));
    }
    (s, None)
}

fn strip_supplemental_prefix(s: &str) -> (&str, bool) {
    // Check full suffix first, then progressively shorter prefixes down to ".s" or trailing "."
    // (Google Takeout truncates the combined filename before ".json" around 46 chars).
    for len in (1..=SUPPLEMENTAL_SUFFIX.len()).rev() {
        let prefix = &SUPPLEMENTAL_SUFFIX[..len];
        if let Some(stripped) = s.strip_suffix(prefix)
            && !stripped.is_empty()
        {
            // Avoid stripping a real 1-letter extension like `.s` unless `stripped` already has an extension
            // or `len >= 3` (e.g. `.su`, `.sup`, ... `.supplemental-metadata`).
            if len >= 3 || stripped.contains('.') {
                return (stripped, true);
            }
        }
    }
    (s, false)
}

/// Insert `(N)` before the last extension of a filename: `IMG_1234.jpg` + `1` -> `IMG_1234(1).jpg`.
fn insert_collision_before_ext(stem_with_ext: &str, num: &str) -> String {
    match stem_with_ext.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}({num}).{ext}"),
        _ => format!("{stem_with_ext}({num})"),
    }
}

fn is_valid_title_field(title: Option<&str>) -> Option<&str> {
    let t = title?;
    if t.is_empty() || t.contains('/') {
        return None;
    }
    Some(t)
}

pub fn reconcile_entries(conn: &Connection) -> Result<ReconciliationSummary> {
    let mut media_rows = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id,path FROM entries WHERE kind IN ('photo','video') ORDER BY id")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let path: String = r.get(1)?;
            let (dir, base) = split_dir_base(&path);
            media_rows.push(MediaRow {
                id,
                dir: dir.to_owned(),
                base: base.to_owned(),
                dir_nfc: normalize_nfc(dir),
                base_nfc: normalize_nfc(base),
            });
        }
    }

    let mut sidecar_rows = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id,path,target,title FROM entries WHERE kind='sidecar' ORDER BY id")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let path: String = r.get(1)?;
            let target: Option<String> = r.get(2)?;
            let title: Option<String> = r.get(3)?;
            let (dir, base) = split_dir_base(&path);
            sidecar_rows.push(SidecarRow {
                id,
                dir: dir.to_owned(),
                base: base.to_owned(),
                dir_nfc: normalize_nfc(dir),
                base_nfc: normalize_nfc(base),
                target,
                title,
            });
        }
    }

    // Build O(1) lookup indices for media
    let mut media_by_exact: HashMap<(String, String), Vec<usize>> = HashMap::new();
    let mut media_by_nfc: HashMap<(String, String), Vec<usize>> = HashMap::new();
    let mut media_by_dir_nfc: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, m) in media_rows.iter().enumerate() {
        media_by_exact
            .entry((m.dir.clone(), m.base.clone()))
            .or_default()
            .push(idx);
        media_by_nfc
            .entry((m.dir_nfc.clone(), m.base_nfc.clone()))
            .or_default()
            .push(idx);
        media_by_dir_nfc
            .entry(m.dir_nfc.clone())
            .or_default()
            .push(idx);
    }

    // Candidate proposal per sidecar index: (media_idx, rule_name) or explicit failure state
    #[derive(Clone, Debug)]
    enum Outcome {
        Matched {
            media_idx: usize,
            rule: &'static str,
        },
        Ambiguous,
        TitleConflict,
        Orphan,
    }

    let mut outcomes: Vec<Option<Outcome>> = vec![None; sidecar_rows.len()];

    // Pass 1: Exact path + exact target match (100% compatible with legacy exact rule).
    // First count exact target claims to detect multiple sidecars targeting the same exact path.
    let mut exact_target_claims: HashMap<String, Vec<usize>> = HashMap::new();
    for (si, s) in sidecar_rows.iter().enumerate() {
        if let Some(target) = &s.target {
            exact_target_claims
                .entry(target.clone())
                .or_default()
                .push(si);
        }
    }

    for (si, s) in sidecar_rows.iter().enumerate() {
        let Some(target) = &s.target else {
            continue;
        };
        let (t_dir, t_base) = split_dir_base(target);
        if t_dir != s.dir {
            continue;
        }
        let Some(candidates) = media_by_exact.get(&(t_dir.to_owned(), t_base.to_owned())) else {
            continue;
        };
        if candidates.len() != 1 {
            outcomes[si] = Some(Outcome::Ambiguous);
            continue;
        }
        if exact_target_claims
            .get(target)
            .is_some_and(|claims| claims.len() != 1)
        {
            outcomes[si] = Some(Outcome::Ambiguous);
            continue;
        }
        let m = &media_rows[candidates[0]];
        match is_valid_title_field(s.title.as_deref()) {
            Some(title) if title == m.base => {
                outcomes[si] = Some(Outcome::Matched {
                    media_idx: candidates[0],
                    rule: "exact",
                });
            }
            Some(title) if normalize_nfc(title) == m.base_nfc => {
                outcomes[si] = Some(Outcome::Matched {
                    media_idx: candidates[0],
                    rule: "exact-unicode",
                });
            }
            _ => {
                outcomes[si] = Some(Outcome::TitleConflict);
            }
        }
    }

    // Track media already claimed by Pass 1
    let mut media_claims: HashMap<usize, Vec<usize>> = HashMap::new();
    for (si, outcome) in outcomes.iter().enumerate() {
        if let Some(Outcome::Matched { media_idx, .. }) = outcome {
            media_claims.entry(*media_idx).or_default().push(si);
        }
    }

    // Pass 2 & 3: Indexed Unicode-normalized + Takeout truncated/numbered matching
    // for remaining unresolved sidecars.
    for (si, s) in sidecar_rows.iter().enumerate() {
        if outcomes[si].is_some() {
            continue;
        }
        let Some((stem_nfc, collision_num, had_supplemental)) =
            parse_takeout_sidecar_name(&s.base_nfc)
        else {
            outcomes[si] = Some(Outcome::Orphan);
            continue;
        };
        let title_nfc = is_valid_title_field(s.title.as_deref()).map(normalize_nfc);

        // Case 2A: Exact NFC match after stripping `.json` / `.supplemental-metadata` (full or truncated)
        if collision_num.is_none()
            && let Some(candidates) = media_by_nfc.get(&(s.dir_nfc.clone(), stem_nfc.clone()))
        {
            if candidates.len() != 1 {
                outcomes[si] = Some(Outcome::Ambiguous);
                continue;
            }
            let mi = candidates[0];
            let m = &media_rows[mi];
            let rule = if had_supplemental && !s.base.ends_with(".supplemental-metadata.json") {
                "takeout-truncated"
            } else {
                "exact-unicode"
            };
            if title_nfc.as_deref() == Some(m.base_nfc.as_str()) {
                outcomes[si] = Some(Outcome::Matched {
                    media_idx: mi,
                    rule,
                });
                media_claims.entry(mi).or_default().push(si);
            } else {
                outcomes[si] = Some(Outcome::TitleConflict);
            }
            continue;
        }

        // Case 3A: Numbered collision suffix swap: `IMG_1234(1).jpg` <-> `IMG_1234.jpg(1).json`
        if let Some(num) = &collision_num {
            let swapped = insert_collision_before_ext(&stem_nfc, num);
            if let Some(candidates) = media_by_nfc.get(&(s.dir_nfc.clone(), swapped)) {
                if candidates.len() != 1 {
                    outcomes[si] = Some(Outcome::Ambiguous);
                    continue;
                }
                let mi = candidates[0];
                let m = &media_rows[mi];
                // Takeout JSON title for numbered duplicates is typically the base title (`IMG_1234.jpg`)
                // or the numbered filename (`IMG_1234(1).jpg`).
                let title_ok = title_nfc
                    .as_deref()
                    .is_some_and(|t| t == stem_nfc || t == m.base_nfc);
                if title_ok {
                    outcomes[si] = Some(Outcome::Matched {
                        media_idx: mi,
                        rule: "takeout-numbered",
                    });
                    media_claims.entry(mi).or_default().push(si);
                } else {
                    outcomes[si] = Some(Outcome::TitleConflict);
                }
                continue;
            }
        }

        // Case 3B: Google Takeout 46-char filename truncation:
        // Only engage when stem is long (>= 40 chars) and title corroborates the exact candidate.
        if stem_nfc.chars().count() >= 40
            && let Some(dir_media) = media_by_dir_nfc.get(&s.dir_nfc)
        {
            let matched: Vec<usize> = dir_media
                .iter()
                .copied()
                .filter(|&mi| {
                    let m = &media_rows[mi];
                    let prefix_match =
                        m.base_nfc.starts_with(&stem_nfc) || stem_nfc.starts_with(&m.base_nfc);
                    if !prefix_match {
                        return false;
                    }
                    match collision_num.as_deref() {
                        None => true,
                        Some(num) => m.base_nfc.contains(&format!("({num})")),
                    }
                })
                .collect();
            if matched.len() > 1 {
                outcomes[si] = Some(Outcome::Ambiguous);
                continue;
            }
            if matched.len() == 1 {
                let mi = matched[0];
                let m = &media_rows[mi];
                let title_ok = title_nfc.as_deref().is_some_and(|t| {
                    t == m.base_nfc || t.starts_with(&stem_nfc) || m.base_nfc.starts_with(t)
                });
                if title_ok {
                    outcomes[si] = Some(Outcome::Matched {
                        media_idx: mi,
                        rule: "takeout-truncated",
                    });
                    media_claims.entry(mi).or_default().push(si);
                } else {
                    outcomes[si] = Some(Outcome::TitleConflict);
                }
                continue;
            }
        }

        outcomes[si] = Some(Outcome::Orphan);
    }

    // Conflict guard: if ANY media received >1 sidecar claim across all passes,
    // downgrade ALL sidecars claiming that media to `ambiguous` and NEVER auto-bind.
    for claims in media_claims.values() {
        if claims.len() > 1 {
            for &si in claims {
                outcomes[si] = Some(Outcome::Ambiguous);
            }
        }
    }

    // Persist reconciliation outcomes in SQLite
    let mut summary = ReconciliationSummary::default();
    let mut update_matched =
        conn.prepare("UPDATE entries SET relation=?, media_id=? WHERE id=?")?;
    let mut update_unmatched =
        conn.prepare("UPDATE entries SET relation=?, media_id=NULL WHERE id=?")?;

    for (si, s) in sidecar_rows.iter().enumerate() {
        match outcomes[si].as_ref().unwrap_or(&Outcome::Orphan) {
            Outcome::Matched { media_idx, rule } => {
                let media_id = media_rows[*media_idx].id;
                update_matched.execute(params![rule, media_id, s.id])?;
                match *rule {
                    "exact" => summary.exact += 1,
                    "exact-unicode" => summary.unicode_normalized += 1,
                    _ => summary.takeout_heuristic += 1,
                }
            }
            Outcome::Ambiguous => {
                update_unmatched.execute(params!["ambiguous", s.id])?;
                summary.ambiguous += 1;
            }
            Outcome::TitleConflict => {
                update_unmatched.execute(params!["title-conflict", s.id])?;
                summary.title_conflict += 1;
            }
            Outcome::Orphan => {
                update_unmatched.execute(params!["orphan", s.id])?;
                summary.orphan += 1;
            }
        }
    }

    Ok(summary)
}

/// Assign deterministic, collision-free destination output paths after reconciliation.
///
/// - Under `consolidate = true`, identical content in the same account, date bucket and extension
///   shares one content-addressed path while preserving every logical row.
/// - Under `consolidate = false`, preserves clean original filenames whenever unique
///   (case-insensitively) inside the destination folder, appending `--{key[..16]}` only on
///   collisions or Windows-reserved names.
pub fn assign_outputs(
    conn: &Connection,
    account: &str,
    consolidate: bool,
    template: LayoutTemplate,
) -> Result<()> {
    struct EntryForLayout {
        id: i64,
        part_path: String,
        path: String,
        ordinal: i64,
        kind: String,
        sha: String,
        captured: Option<i64>,
    }

    let mut rows_data = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT e.id, p.path, e.path, e.ordinal, e.kind, e.sha,
                    (SELECT s.captured FROM entries s WHERE s.media_id = e.id LIMIT 1)
             FROM entries e
             JOIN parts p ON p.id = e.part
             WHERE e.kind NOT IN ('directory', 'quarantine')
             ORDER BY e.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            rows_data.push(EntryForLayout {
                id: r.get(0)?,
                part_path: r.get(1)?,
                path: r.get(2)?,
                ordinal: r.get(3)?,
                kind: r.get(4)?,
                sha: r.get(5)?,
                captured: r.get(6)?,
            });
        }
    }

    let namespace = blake3::hash(account.as_bytes()).to_hex();
    let mut planned: Vec<(i64, String, String, String)> = Vec::with_capacity(rows_data.len());
    let mut bucket_counts: HashMap<String, usize> = HashMap::new();

    for row in &rows_data {
        let key = blake3::hash(&serde_json::to_vec(&(
            account,
            &row.part_path,
            &row.path,
            row.ordinal,
        ))?)
        .to_hex()
        .to_string();

        let dir_prefix = if row.kind == "photo" || row.kind == "video" {
            match template {
                LayoutTemplate::YearMonth => match row.captured {
                    Some(ts) => {
                        let ym: String = conn.query_row(
                            "SELECT strftime('%Y/%m', ?, 'unixepoch')",
                            [ts],
                            |r| r.get(0),
                        )?;
                        format!("Library/{ym}")
                    }
                    None => "Library/Unknown-Date".to_owned(),
                },
                LayoutTemplate::YearMonthDay => match row.captured {
                    Some(ts) => {
                        let ymd: String = conn.query_row(
                            "SELECT strftime('%Y/%m/%d', ?, 'unixepoch')",
                            [ts],
                            |r| r.get(0),
                        )?;
                        format!("Library/{ymd}")
                    }
                    None => "Library/Unknown-Date".to_owned(),
                },
                LayoutTemplate::OriginalPath => {
                    let rel = safe_relative_dir(&row.path);
                    if rel.is_empty() {
                        "Library/Original".to_owned()
                    } else {
                        format!("Library/Original/{rel}")
                    }
                }
            }
        } else {
            "Evidence".to_owned()
        };

        if consolidate {
            let extension = row
                .path
                .rsplit('/')
                .next()
                .and_then(|n| n.rsplit_once('.'))
                .map(|(_, x)| x.to_ascii_lowercase())
                .filter(|x| x.len() <= 10 && x.bytes().all(|b| b.is_ascii_alphanumeric()))
                .unwrap_or_default();
            let name = format!("{}-{}", &namespace[..16], row.sha);
            let file = if extension.is_empty() {
                name
            } else {
                format!("{name}.{extension}")
            };
            let full = format!("{dir_prefix}/{file}");
            planned.push((row.id, dir_prefix, key, full));
        } else {
            let candidate_file = safe_filename(&row.path, &key, false);
            let candidate_full = format!("{dir_prefix}/{candidate_file}");
            *bucket_counts
                .entry(candidate_full.to_lowercase())
                .or_insert(0) += 1;
            planned.push((row.id, dir_prefix, key, candidate_full));
        }
    }

    let mut update = conn.prepare("UPDATE entries SET output=? WHERE id=?")?;
    for (idx, (id, dir_prefix, key, candidate_full)) in planned.into_iter().enumerate() {
        let final_output = if consolidate {
            candidate_full
        } else if bucket_counts
            .get(&candidate_full.to_lowercase())
            .copied()
            .unwrap_or(0)
            > 1
        {
            let suffixed = safe_filename(&rows_data[idx].path, &key, true);
            format!("{dir_prefix}/{suffixed}")
        } else {
            candidate_full
        };
        update.execute(params![final_output, id])?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_takeout_sidecar_variants() {
        assert_eq!(
            parse_takeout_sidecar_name("photo.jpg.supplemental-metadata.json"),
            Some(("photo.jpg".to_owned(), None, true))
        );
        assert_eq!(
            parse_takeout_sidecar_name("very_long_name.jpg.supplemental-met.json"),
            Some(("very_long_name.jpg".to_owned(), None, true))
        );
        assert_eq!(
            parse_takeout_sidecar_name("IMG_1234.jpg(1).json"),
            Some(("IMG_1234.jpg".to_owned(), Some("1".to_owned()), false))
        );
        assert_eq!(
            parse_takeout_sidecar_name("IMG_1234.jpg.supplemental-metadata(2).json"),
            Some(("IMG_1234.jpg".to_owned(), Some("2".to_owned()), true))
        );
    }

    #[test]
    fn reconcile_handles_unicode_nfd_truncation_and_numbered_collisions() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(include_str!("schema.sql"))?;
        conn.execute("INSERT INTO parts(path) VALUES('/src')", [])?;

        // 1. macOS NFD filename vs NFC JSON title
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state) VALUES(1,?,0,'photo',10,'s1','b1','pending')",
            ["Album/e\u{0301}te\u{0301}.jpg"],
        )?;
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state,target,title,captured) VALUES(1,?,0,'sidecar',10,'s2','b2','pending',?,?,946684800)",
            ["Album/été.jpg.supplemental-metadata.json", "Album/été.jpg", "été.jpg"],
        )?;

        // 2. Truncated .supplemental-meta.json
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state) VALUES(1,'Album/long_photo_01.jpg',0,'photo',10,'s3','b3','pending')",
            [],
        )?;
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state,target,title,captured) VALUES(1,'Album/long_photo_01.jpg.supplemental-meta.json',0,'sidecar',10,'s4','b4','pending','Album/long_photo_01.jpg.supplemental-meta','long_photo_01.jpg',946684801)",
            [],
        )?;

        // 3. Numbered collision IMG_1234(1).jpg <-> IMG_1234.jpg(1).json
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state) VALUES(1,'Album/IMG_1234(1).jpg',0,'photo',10,'s5','b5','pending')",
            [],
        )?;
        conn.execute(
            "INSERT INTO entries(part,path,ordinal,kind,size,sha,blake,state,target,title,captured) VALUES(1,'Album/IMG_1234.jpg(1).json',0,'sidecar',10,'s6','b6','pending','Album/IMG_1234.jpg(1)','IMG_1234.jpg',946684802)",
            [],
        )?;

        let summary = reconcile_entries(&conn)?;
        assert_eq!(summary.unicode_normalized, 1);
        assert_eq!(summary.takeout_heuristic, 2);
        assert_eq!(summary.orphan, 0);
        assert_eq!(summary.ambiguous, 0);

        let matched_count: i64 = conn.query_row(
            "SELECT count(*) FROM entries WHERE kind='sidecar' AND media_id IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(matched_count, 3);
        Ok(())
    }
}
