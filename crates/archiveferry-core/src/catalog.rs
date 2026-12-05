use crate::{content, db, lock, paths, transfer};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

/// The plan is immutable. A review changes only the logical relationship.
pub fn resolve(job: &Path, sidecar: i64, media: i64) -> Result<()> {
    let _guard = lock(job)?;
    let mut c = db(job)?;
    let tx = c.transaction()?;
    let previous: Option<i64> = tx
        .query_row(
            "SELECT media_id FROM entries WHERE id=? AND kind='sidecar'",
            [sidecar],
            |r| r.get(0),
        )
        .context("unknown sidecar id")?;
    let is_media: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM entries WHERE id=? AND kind IN ('photo','video'))",
        [media],
        |r| r.get(0),
    )?;
    ensure!(is_media, "unknown media id");
    let occupied: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM entries WHERE media_id=? AND id!=?)",
        params![media, sidecar],
        |r| r.get(0),
    )?;
    ensure!(
        !occupied,
        "media already has a resolved sidecar; inspect the existing association"
    );
    if previous == Some(media) {
        return Ok(());
    }
    tx.execute(
        "UPDATE entries SET media_id=?,relation='manual' WHERE id=?",
        params![media, sidecar],
    )?;
    tx.execute(
        "INSERT INTO events(operation,detail) VALUES('resolve',?)",
        [json!({"sidecar":sidecar,"previous_media":previous,"media":media}).to_string()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Return all unresolved sidecar entries along with candidate media in the same source folder.
/// Used by interactive CLI conflict resolution, the web UI and the Tauri desktop app.
pub fn list_conflicts(job: &Path) -> Result<Value> {
    let c = db(job)?;
    let mut sidecars = Vec::new();
    {
        let mut stmt = c.prepare(
            "SELECT id,path,relation,title,captured FROM entries
             WHERE kind='sidecar' AND media_id IS NULL ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            sidecars.push((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ));
        }
    }
    let mut media_all = Vec::new();
    {
        let mut stmt = c.prepare(
            "SELECT m.id,m.path,m.kind,m.size,
                    EXISTS(SELECT 1 FROM entries s WHERE s.media_id=m.id)
             FROM entries m WHERE m.kind IN ('photo','video') ORDER BY m.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            media_all.push((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, bool>(4)?,
            ));
        }
    }
    let mut out = Vec::new();
    for (sid, spath, relation, title, captured) in sidecars {
        let sdir = spath.rsplit_once('/').map_or("", |(d, _)| d);
        let candidates: Vec<Value> = media_all
            .iter()
            .filter(|(_, mpath, _, _, occupied)| {
                !occupied && mpath.rsplit_once('/').map_or("", |(d, _)| d) == sdir
            })
            .take(25)
            .map(|(mid, mpath, mkind, msize, _)| {
                json!({"media_id": mid, "path": mpath, "kind": mkind, "bytes": msize})
            })
            .collect();
        out.push(json!({
            "sidecar_id": sid,
            "path": spath,
            "relation": relation,
            "title": title,
            "capture_epoch_utc": captured,
            "candidates": candidates
        }));
    }
    Ok(json!({ "count": out.len(), "conflicts": out }))
}

fn read_json(c: &Connection, root: &Path, id: i64) -> Result<Value> {
    let (relative, size, sha): (String, i64, String) = c.query_row(
        "SELECT output,size,sha FROM entries WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(size <= 1024 * 1024, "metadata above parse limit");
    let path = paths::output(root, &relative, false)?;
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "metadata must be a regular file"
    );
    let bytes = content::stream(
        &mut fs::File::open(path)?,
        size.try_into()?,
        &mut io::sink(),
        true,
    )?;
    ensure!(bytes.sha == sha, "changed metadata evidence");
    Ok(serde_json::from_slice(&bytes.json)?)
}

pub fn catalog(job: &Path, out: impl Write) -> Result<()> {
    catalog_with_options(job, out, false)
}

/// Export the verified logical media and album catalog as JSON Lines.
///
/// By default performs a full destination verification first; pass `skip_verify = true`
/// when exporting immediately after a verified migration on large network shares
/// (each read JSON sidecar/album evidence file is still verified against its planned SHA-256).
pub fn catalog_with_options(job: &Path, mut out: impl Write, skip_verify: bool) -> Result<()> {
    if !skip_verify {
        transfer::verify(job)?;
    }
    let _guard = lock(job)?;
    let c = db(job)?;
    let (root, identity, account): (String, String, String) =
        c.query_row("SELECT destination,identity,account FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    let root = Path::new(&root);
    ensure!(
        paths::identity(root)? == identity,
        "destination identity changed"
    );
    c.execute_batch("CREATE TEMP TABLE folders(entry INTEGER PRIMARY KEY,parent TEXT NOT NULL); CREATE INDEX temp.folder_index ON folders(parent);")?;
    let mut insert = c.prepare("INSERT INTO folders VALUES(?,?)")?;
    let mut entries =
        c.prepare("SELECT id,path FROM entries WHERE kind IN ('photo','video','album')")?;
    let mut rows = entries.query([])?;
    while let Some(r) = rows.next()? {
        let path: String = r.get(1)?;
        insert.execute(params![
            r.get::<_, i64>(0)?,
            path.rsplit_once('/').map_or("", |(p, _)| p)
        ])?;
    }
    // Multiple library records may point at one output. An album's folder is evidence only
    // when it has exactly one album metadata marker within the assembled export.
    c.execute_batch("CREATE TEMP TABLE album_folders AS SELECT f.parent,count(*) n,min(e.id) album FROM folders f JOIN entries e ON e.id=f.entry WHERE e.kind='album' GROUP BY f.parent;
        CREATE UNIQUE INDEX temp.album_parent ON album_folders(parent);")?;
    let mut query=c.prepare("SELECT e.id,e.kind,e.path,e.ordinal,p.path,e.output,e.sha,s.id,s.relation,s.captured,
            CASE WHEN a.n=1 THEN a.album END,coalesce(a.n,0)
        FROM folders f JOIN entries e ON e.id=f.entry JOIN parts p ON e.part=p.id
        LEFT JOIN entries s ON s.media_id=e.id LEFT JOIN album_folders a ON a.parent=f.parent ORDER BY e.id")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let kind: String = r.get(1)?;
        let path: String = r.get(2)?;
        let ordinal: i64 = r.get(3)?;
        let part: String = r.get(4)?;
        let key = blake3::hash(&serde_json::to_vec(&(&account, &part, &path, ordinal))?).to_hex();
        let mut item = json!({"schema":1,"id":id,"key":key.as_str(),"kind":kind,"account":account,"part":part,"path":path,"ordinal":ordinal,"output":r.get::<_,String>(5)?,"sha256":r.get::<_,String>(6)?});
        if kind == "album" {
            item["provider_metadata"] = read_json(&c, root, id)?;
        } else {
            item["album_entry_id"] = json!(r.get::<_, Option<i64>>(10)?);
            item["album_marker_count"] = json!(r.get::<_, i64>(11)?);
            if let Some(sidecar) = r.get::<_, Option<i64>>(7)? {
                let v = read_json(&c, root, sidecar)?;
                item["metadata"] = json!({"source_entry_id":sidecar,"rule":r.get::<_,String>(8)?,
                    "capture_epoch_utc":r.get::<_,Option<i64>>(9)?,"title":v.get("title"),"description":v.get("description"),
                    "favorite":v.get("favorited"),"provider_gps":v.get("geoData"),"exif_gps":v.get("geoDataExif"),
                    "provider_creation_time":v.get("creationTime")});
            }
        }
        serde_json::to_writer(&mut out, &item)?;
        writeln!(out)?;
    }
    ensure!(
        paths::identity(root)? == identity,
        "destination identity changed"
    );
    Ok(())
}
