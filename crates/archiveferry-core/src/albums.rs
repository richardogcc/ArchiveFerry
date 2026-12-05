//! Dedicated album manifest and optional folder/hardlink export.
//!
//! Never claims native NAS album creation when only manifests or folders are written.

use crate::{
    content, db, lock, metadata, paths,
    transfer::{Target, publish},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, io, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlbumExportMode {
    /// Export JSON manifests under `Albums/` only (recommended default for NAS indexers).
    #[default]
    Manifests,
    /// Export JSON manifests plus hardlinks under `Albums/<album>/` (warns about shared inodes).
    Hardlinks,
    /// Export JSON manifests plus independent verified copies under `Albums/<album>/`.
    Copies,
}

impl AlbumExportMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manifests => "manifests",
            Self::Hardlinks => "hardlinks",
            Self::Copies => "copies",
        }
    }
}

fn read_verified_json(root: &Path, relative: &str, size: i64, sha: &str) -> Result<Value> {
    ensure!(size <= 1024 * 1024, "album metadata above parse limit");
    let path = paths::output(root, relative, false)?;
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "album metadata is not a regular file"
    );
    let bytes = content::stream(
        &mut fs::File::open(path)?,
        u64::try_from(size)?,
        &mut io::sink(),
        true,
    )?;
    ensure!(bytes.sha == sha, "album metadata SHA-256 mismatch");
    Ok(serde_json::from_slice(&bytes.json)?)
}

pub fn export_albums(job: &Path, mode: AlbumExportMode) -> Result<Value> {
    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;
    let _dest_guard = target.lock_files(true)?;
    let account: String = conn.query_row("SELECT account FROM job", [], |r| r.get(0))?;

    struct AlbumRow {
        id: i64,
        parent: String,
        output: String,
        size: i64,
        sha: String,
    }

    let mut albums_by_parent: HashMap<String, Vec<AlbumRow>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id,path,output,size,sha FROM entries WHERE kind='album' AND output IS NOT NULL AND state='verified' ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(1)?;
            let parent = path.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
            albums_by_parent
                .entry(parent.clone())
                .or_default()
                .push(AlbumRow {
                    id: r.get(0)?,
                    parent,
                    output: r.get(2)?,
                    size: r.get(3)?,
                    sha: r.get(4)?,
                });
        }
    }

    struct MediaMember {
        id: i64,
        path: String,
        ordinal: i64,
        part: String,
        output: String,
        sha: String,
        size: i64,
    }
    let mut media_by_parent: HashMap<String, Vec<MediaMember>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT e.id,e.path,e.ordinal,p.path,e.output,e.sha,e.size
             FROM entries e JOIN parts p ON p.id=e.part
             WHERE e.kind IN ('photo','video') AND e.output IS NOT NULL AND e.state='verified'
             ORDER BY e.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(1)?;
            let parent = path.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
            media_by_parent
                .entry(parent)
                .or_default()
                .push(MediaMember {
                    id: r.get(0)?,
                    path,
                    ordinal: r.get(2)?,
                    part: r.get(3)?,
                    output: r.get(4)?,
                    sha: r.get(5)?,
                    size: r.get(6)?,
                });
        }
    }

    let mut warnings: Vec<String> = Vec::new();
    if mode == AlbumExportMode::Hardlinks {
        warnings.push("Hardlinks share underlying file bytes with Library/; editing an album link modifies the Library file, and indexing both Albums/ and Library/ will show duplicates.".to_owned());
    } else if mode == AlbumExportMode::Copies {
        warnings.push("Album copies use additional storage; configure your NAS Photos app to index only Library/ to avoid duplicate entries.".to_owned());
    }

    let mut index_entries = Vec::new();
    let mut exported_manifests = 0usize;
    let mut ambiguous_album_folders = 0usize;
    let mut hardlink_failures = 0usize;

    let mut sorted_parents: Vec<String> = albums_by_parent.keys().cloned().collect();
    sorted_parents.sort();

    for parent in sorted_parents {
        let group = &albums_by_parent[&parent];
        if group.len() != 1 {
            ambiguous_album_folders += 1;
            warnings.push(format!(
                "Folder {parent:?} has {} album markers; skipped automatic membership inference.",
                group.len()
            ));
            continue;
        }
        let album = &group[0];
        let meta = read_verified_json(&target.root, &album.output, album.size, &album.sha)?;
        let title = meta["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| album.parent.rsplit('/').next().unwrap_or("album"));
        let safe_slug = metadata::safe_filename(title, &album.sha, false);
        let manifest_rel = format!("Albums/{safe_slug}--{}.album.json", &album.sha[..8]);

        let members = media_by_parent
            .get(&album.parent)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut member_records = Vec::with_capacity(members.len());

        for m in members {
            let key = blake3::hash(&serde_json::to_vec(&(
                &account, &m.part, &m.path, m.ordinal,
            ))?)
            .to_hex()
            .to_string();

            let mut album_member_path: Option<String> = None;
            if mode != AlbumExportMode::Manifests {
                let member_name = metadata::safe_filename(&m.path, &key, false);
                let rel = format!("Albums/{safe_slug}--{}/{member_name}", &album.sha[..8]);
                let src_full = paths::output(&target.root, &m.output, false)?;
                let dst_full = paths::output(&target.root, &rel, true)?;
                match mode {
                    AlbumExportMode::Hardlinks => {
                        if !dst_full.exists() {
                            match fs::hard_link(&src_full, &dst_full) {
                                Ok(()) => album_member_path = Some(rel),
                                Err(e) => {
                                    hardlink_failures += 1;
                                    warnings.push(format!(
                                        "Hardlink unsupported or failed for {rel}: {e}"
                                    ));
                                }
                            }
                        } else {
                            album_member_path = Some(rel);
                        }
                    }
                    AlbumExportMode::Copies => {
                        let mut reader = fs::File::open(&src_full)?;
                        publish(
                            &conn,
                            &target,
                            &rel,
                            &mut reader,
                            u64::try_from(m.size)?,
                            &m.sha,
                        )?;
                        album_member_path = Some(rel);
                    }
                    AlbumExportMode::Manifests => unreachable!(),
                }
            }

            member_records.push(json!({
                "media_id": m.id,
                "key": key,
                "source_path": m.path,
                "library_output": m.output,
                "album_output": album_member_path,
                "sha256": m.sha
            }));
        }

        let manifest_doc = json!({
            "schema": 1,
            "native_nas_album_created": false,
            "album_entry_id": album.id,
            "account": account,
            "source_folder": album.parent,
            "title": title,
            "description": meta.get("description"),
            "provider_metadata": meta,
            "member_count": member_records.len(),
            "members": member_records
        });
        let raw = serde_json::to_vec_pretty(&manifest_doc)?;
        let sha = format!("{:x}", Sha256::digest(&raw));
        publish(
            &conn,
            &target,
            &manifest_rel,
            &mut raw.as_slice(),
            raw.len() as u64,
            &sha,
        )?;
        exported_manifests += 1;
        index_entries.push(json!({
            "album_entry_id": album.id,
            "title": title,
            "member_count": members.len(),
            "manifest": manifest_rel,
            "sha256": sha
        }));
    }

    let index_doc = json!({
        "schema": 1,
        "account": account,
        "mode": mode.as_str(),
        "native_nas_album_created": false,
        "albums": index_entries,
        "warnings": warnings
    });
    let index_raw = serde_json::to_vec_pretty(&index_doc)?;
    let index_sha = format!("{:x}", Sha256::digest(&index_raw));
    let index_rel = format!("Albums/index-{}.json", &index_sha[..12]);
    publish(
        &conn,
        &target,
        &index_rel,
        &mut index_raw.as_slice(),
        index_raw.len() as u64,
        &index_sha,
    )?;
    target.record_sync(&conn)?;
    conn.execute(
        "INSERT INTO events(operation,detail) VALUES('export-albums',?)",
        [json!({
            "mode": mode.as_str(),
            "exported_manifests": exported_manifests,
            "ambiguous_folders": ambiguous_album_folders,
            "index": index_rel
        })
        .to_string()],
    )?;

    Ok(json!({
        "mode": mode.as_str(),
        "native_nas_album_created": false,
        "exported_manifests": exported_manifests,
        "ambiguous_album_folders": ambiguous_album_folders,
        "hardlink_failures": hardlink_failures,
        "index_manifest": index_rel,
        "warnings": warnings
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_export_mode_strings() {
        assert_eq!(AlbumExportMode::Manifests.as_str(), "manifests");
        assert_eq!(AlbumExportMode::Hardlinks.as_str(), "hardlinks");
        assert_eq!(AlbumExportMode::Copies.as_str(), "copies");
    }
}
