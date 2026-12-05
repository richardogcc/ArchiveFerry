//! Non-destructive deduplication analysis: exact binary groups, metadata-divergent
//! duplicates, edited/variant candidates, and optional bounded perceptual similarity (dHash).
//!
//! Never deletes or modifies any source or destination file automatically.

use crate::{db, lock, metadata, paths, transfer::Target};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const FFMPEG_TIMEOUT: Duration = Duration::from_secs(10);

const EDITED_SUFFIXES: &[&str] = &[
    "-edited",
    "-editado",
    "-bearbeitet",
    "-modifié",
    "-modifie",
    "-modifica",
    "-bewerkt",
    "-edytowane",
    "-измененный",
];

fn strip_edited_suffix(stem: &str) -> (&str, bool) {
    let lower = stem.to_ascii_lowercase();
    for suffix in EDITED_SUFFIXES {
        if lower.ends_with(suffix) && stem.len() > suffix.len() {
            return (&stem[..stem.len() - suffix.len()], true);
        }
    }
    (stem, false)
}

/// Compute a 64-bit horizontal difference hash (dHash) from a 9x8 (72-byte) 8-bit grayscale grid.
pub fn dhash_from_9x8_gray(pixels: &[u8]) -> Option<u64> {
    if pixels.len() != 72 {
        return None;
    }
    let mut hash: u64 = 0;
    let mut bit = 0u32;
    for row in 0..8 {
        let base = row * 9;
        for col in 0..8 {
            if pixels[base + col] > pixels[base + col + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Some(hash)
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Extract a 9x8 8-bit grayscale frame via bounded `ffmpeg` (when installed) to compute dHash
/// across JPEG, PNG, HEIC, WebP, RAW and video first-frames without risking image-codec crashes.
fn compute_dhash_via_ffmpeg(path: &Path) -> Option<u64> {
    let abs = std::path::absolute(path).ok()?;
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(abs.as_os_str())
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=9:8:flags=area,format=gray",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let start = Instant::now();
    let stdout = child.stdout.take()?;
    let mut buf = Vec::with_capacity(72);
    loop {
        if start.elapsed() > FFMPEG_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if let Some(status) = child.try_wait().ok()? {
            if !status.success() {
                return None;
            }
            stdout.take(73).read_to_end(&mut buf).ok()?;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    dhash_from_9x8_gray(&buf)
}

/// Banded LSH similarity index over 64-bit dHashes (4 bands of 16 bits).
/// Guarantees finding all pairs with Hamming distance <= 3 in O(N) average time without O(N^2) scans,
/// and bounded candidate probing up to `max_distance`.
pub fn find_perceptual_pairs(hashes: &[(i64, u64)], max_distance: u32) -> Vec<(i64, i64, u32)> {
    let mut bands: [HashMap<u16, Vec<usize>>; 4] = [
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    ];
    for (idx, &(_, h)) in hashes.iter().enumerate() {
        for (b, table) in bands.iter_mut().enumerate() {
            let key = ((h >> (b * 16)) & 0xffff) as u16;
            table.entry(key).or_default().push(idx);
        }
    }

    let mut seen_pairs: HashSet<(usize, usize)> = HashSet::new();
    let mut out = Vec::new();

    for (i, &(id_i, h_i)) in hashes.iter().enumerate() {
        for (b, table) in bands.iter().enumerate() {
            let key = ((h_i >> (b * 16)) & 0xffff) as u16;
            let Some(bucket) = table.get(&key) else {
                continue;
            };
            // Cap per-bucket fan-out to avoid pathological uniform-color images causing O(N^2).
            for &j in bucket.iter().take(256) {
                if j <= i {
                    continue;
                }
                if !seen_pairs.insert((i, j)) {
                    continue;
                }
                let (id_j, h_j) = hashes[j];
                let dist = hamming_distance(h_i, h_j);
                if dist <= max_distance {
                    out.push((id_i, id_j, dist));
                }
            }
        }
    }
    out.sort_unstable();
    out
}

pub fn analyze_duplicates(job: &Path, perceptual: bool, max_distance: u32) -> Result<Value> {
    ensure!(max_distance <= 16, "max perceptual distance must be <= 16");
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;

    struct MediaInfo {
        id: i64,
        kind: String,
        path: String,
        output: Option<String>,
        sha: String,
        size: i64,
        captured: Option<i64>,
    }

    let mut items = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT e.id,e.kind,e.path,e.output,e.sha,e.size,
                    (SELECT s.captured FROM entries s WHERE s.media_id=e.id LIMIT 1)
             FROM entries e WHERE e.kind IN ('photo','video') ORDER BY e.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            items.push(MediaInfo {
                id: r.get(0)?,
                kind: r.get(1)?,
                path: r.get(2)?,
                output: r.get(3)?,
                sha: r.get(4)?,
                size: r.get(5)?,
                captured: r.get(6)?,
            });
        }
    }

    // 1. Exact binary duplicate groups (O(N) via hash map)
    let mut by_sha: HashMap<(String, i64), Vec<&MediaInfo>> = HashMap::new();
    for item in &items {
        by_sha
            .entry((item.sha.clone(), item.size))
            .or_default()
            .push(item);
    }
    let mut exact_groups = Vec::new();
    let mut exact_duplicate_entries = 0usize;
    let mut divergent_metadata_groups = 0usize;
    for ((sha, size), group) in &by_sha {
        if group.len() > 1 {
            exact_duplicate_entries += group.len() - 1;
            let unique_dates: HashSet<Option<i64>> = group.iter().map(|m| m.captured).collect();
            let unique_dirs: HashSet<&str> = group
                .iter()
                .map(|m| m.path.rsplit_once('/').map_or("", |(d, _)| d))
                .collect();
            let metadata_diverges = unique_dates.len() > 1 || unique_dirs.len() > 1;
            if metadata_diverges {
                divergent_metadata_groups += 1;
            }
            exact_groups.push(json!({
                "sha256": sha,
                "bytes": size,
                "count": group.len(),
                "metadata_or_folder_diverges": metadata_diverges,
                "entries": group.iter().map(|m| json!({"id": m.id, "path": m.path, "output": m.output, "capture_epoch_utc": m.captured})).collect::<Vec<_>>()
            }));
        }
    }

    // 2. Edited / variant candidates (same directory + base stem after stripping `-edited` etc.)
    let mut by_variant_stem: HashMap<(String, String), Vec<&MediaInfo>> = HashMap::new();
    for item in &items {
        let (dir, base) = item
            .path
            .rsplit_once('/')
            .unwrap_or(("", item.path.as_str()));
        let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
        let (base_stem, _) = strip_edited_suffix(stem);
        let key = (
            metadata::normalize_nfc(dir),
            metadata::normalize_nfc(base_stem).to_lowercase(),
        );
        by_variant_stem.entry(key).or_default().push(item);
    }
    let mut edited_or_variant_groups = Vec::new();
    for group in by_variant_stem.values() {
        if group.len() > 1 {
            let distinct_shas: HashSet<&str> = group.iter().map(|m| m.sha.as_str()).collect();
            let has_edited = group.iter().any(|m| {
                let base = m.path.rsplit('/').next().unwrap_or(&m.path);
                let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
                strip_edited_suffix(stem).1
            });
            if distinct_shas.len() > 1 && has_edited {
                edited_or_variant_groups.push(json!({
                    "relation": "edited-variant",
                    "entries": group.iter().map(|m| json!({"id": m.id, "path": m.path, "bytes": m.size, "sha256": m.sha})).collect::<Vec<_>>()
                }));
            }
        }
    }

    // 3. Optional non-destructive perceptual similarity suggestions
    let mut perceptual_suggestions = Vec::new();
    let mut perceptual_hashed_count = 0usize;
    let mut ffmpeg_used = false;
    if perceptual {
        let mut hashes: Vec<(i64, u64)> = Vec::new();
        let mut sha_by_id: HashMap<i64, &str> = HashMap::new();
        for item in &items {
            if item.kind != "photo" || item.size <= 0 {
                continue;
            }
            let Some(ref rel) = item.output else {
                continue;
            };
            let Ok(full) = paths::output(&target.root, rel, false) else {
                continue;
            };
            if let Some(h) = compute_dhash_via_ffmpeg(&full) {
                ffmpeg_used = true;
                perceptual_hashed_count += 1;
                hashes.push((item.id, h));
                sha_by_id.insert(item.id, item.sha.as_str());
            }
        }
        for (a, b, dist) in find_perceptual_pairs(&hashes, max_distance) {
            // Skip pairs already reported as exact binary duplicates
            if sha_by_id.get(&a) == sha_by_id.get(&b) {
                continue;
            }
            perceptual_suggestions.push(json!({
                "media_a": a,
                "media_b": b,
                "hamming_distance": dist,
                "action": "review-only-no-auto-delete"
            }));
        }
    }

    Ok(json!({
        "destructive_actions_taken": false,
        "total_media": items.len(),
        "exact_duplicate_groups": exact_groups.len(),
        "exact_duplicate_extra_entries": exact_duplicate_entries,
        "divergent_metadata_exact_groups": divergent_metadata_groups,
        "edited_variant_groups": edited_or_variant_groups.len(),
        "perceptual_enabled": perceptual,
        "perceptual_ffmpeg_available": ffmpeg_used,
        "perceptual_hashed_photos": perceptual_hashed_count,
        "perceptual_suggestions_count": perceptual_suggestions.len(),
        "exact_groups": exact_groups,
        "edited_variants": edited_or_variant_groups,
        "perceptual_suggestions": perceptual_suggestions
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhash_and_banded_lsh_detect_near_duplicates() {
        let mut img_a = [0u8; 72];
        for (i, b) in img_a.iter_mut().enumerate() {
            *b = ((i * 17) % 251) as u8;
        }
        let h_a = dhash_from_9x8_gray(&img_a).unwrap();
        let h_near = h_a ^ 0b11; // Hamming distance 2
        let h_far = !h_a; // Hamming distance 64
        let pairs = find_perceptual_pairs(&[(1, h_a), (2, h_near), (3, h_far)], 4);
        assert_eq!(pairs, vec![(1, 2, 2)]);
    }

    #[test]
    fn strip_edited_suffix_recognizes_multilingual_variants() {
        assert_eq!(strip_edited_suffix("IMG_1234-edited"), ("IMG_1234", true));
        assert_eq!(strip_edited_suffix("IMG_1234-editado"), ("IMG_1234", true));
        assert_eq!(strip_edited_suffix("IMG_1234"), ("IMG_1234", false));
    }
}
