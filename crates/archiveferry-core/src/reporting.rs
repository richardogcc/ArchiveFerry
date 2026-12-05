use crate::db;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

pub fn status(job: &Path) -> Result<Value> {
    let c = db(job)?;
    let (ready, account, engine): (bool, String, String) =
        c.query_row("SELECT ready,account,engine FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    let mut summary = c.query_row("SELECT count(*),count(output),coalesce(sum(size),0),count(*) FILTER(WHERE state='verified'),count(*) FILTER(WHERE state='failed'),count(*) FILTER(WHERE kind='sidecar' AND relation NOT IN ('exact','manual')) FROM entries",[],|r|Ok(json!({
        "entries":r.get::<_,i64>(0)?,"planned_files":r.get::<_,i64>(1)?,"source_bytes":r.get::<_,i64>(2)?,"verified_files":r.get::<_,i64>(3)?,"failed_files":r.get::<_,i64>(4)?,"unresolved_sidecars":r.get::<_,i64>(5)?
    })))?;
    let (physical, needed, repeated):(i64,i64,i64) = c.query_row("SELECT count(*),coalesce(sum(size),0),coalesce(sum(n-1),0) FROM (SELECT min(size) size,count(*) n FROM entries WHERE output IS NOT NULL GROUP BY output)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    summary["physical_files"] = physical.into();
    summary["planned_output_bytes"] = needed.into();
    summary["shared_output_references"] = repeated.into();
    if crate::restore::has_derivatives(&c)? {
        let (all, verified): (i64, i64) = c.query_row(
            "SELECT count(*),count(*) FILTER(WHERE verified=1) FROM restorations",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        summary["derivative_records"] = all.into();
        summary["verified_derivatives"] = verified.into();
    }
    let last: Option<String> = c.query_row(
        "SELECT (SELECT operation||': '||detail FROM events ORDER BY rowid DESC LIMIT 1)",
        [],
        |r| r.get(0),
    )?;
    Ok(
        json!({"schema":1,"engine":engine,"account":account,"plan_ready":ready,"counts":summary,"latest_event":last}),
    )
}

/// Stream a SQLite snapshot so large inventories do not become one in-memory JSON array.
pub fn report(job: &Path, mut out: impl Write, checksums: bool) -> Result<()> {
    let mut c = db(job)?;
    let tx = c.transaction()?;
    let (account, ready): (String, bool) =
        tx.query_row("SELECT account,ready FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    ensure!(
        ready,
        "incomplete inventory; use status to inspect planning errors"
    );
    if checksums {
        let mut stmt=tx.prepare("SELECT sha,output FROM entries WHERE output IS NOT NULL GROUP BY sha,output ORDER BY output")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            writeln!(
                out,
                "{}  {}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?
            )?;
        }
        if crate::restore::has_derivatives(&tx)? {
            let mut query =
                tx.prepare("SELECT DISTINCT sha,output FROM restorations ORDER BY output")?;
            let mut rows = query.query([])?;
            while let Some(r) = rows.next()? {
                writeln!(
                    out,
                    "{}  {}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?
                )?;
            }
        }
        return Ok(());
    }
    let mut stmt = tx.prepare("SELECT e.id,p.path,e.path,e.ordinal,e.kind,e.size,e.sha,e.blake,e.output,e.state,e.relation,e.media_id,e.captured,e.error,e.title FROM entries e JOIN parts p ON e.part=p.id ORDER BY e.id")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let sha: String = r.get(6)?;
        let output: Option<String> = r.get(8)?;
        {
            let record = json!({"schema":1,"id":r.get::<_,i64>(0)?,"account":account,"part":r.get::<_,String>(1)?,
                "path":r.get::<_,String>(2)?,"ordinal":r.get::<_,i64>(3)?,"kind":r.get::<_,String>(4)?,
                "bytes":r.get::<_,i64>(5)?,"sha256":sha,"blake3":r.get::<_,String>(7)?,"output":output,
                "state":r.get::<_,String>(9)?,"sidecar_match":r.get::<_,Option<String>>(10)?,
                "media_id":r.get::<_,Option<i64>>(11)?,"capture_epoch_utc":r.get::<_,Option<i64>>(12)?,
                "error":r.get::<_,Option<String>>(13)?,"title":r.get::<_,Option<String>>(14)?});
            serde_json::to_writer(&mut out, &record)?;
            writeln!(out)?;
        }
    }
    Ok(())
}

pub fn audit(job: &Path, mut out: impl Write) -> Result<()> {
    let c = db(job)?;
    let mut query = c.prepare("SELECT rowid,time,operation,detail FROM events ORDER BY rowid")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        serde_json::to_writer(
            &mut out,
            &json!({"id":row.get::<_,i64>(0)?,"utc":row.get::<_,String>(1)?,"operation":row.get::<_,String>(2)?,"detail":row.get::<_,String>(3)?}),
        )?;
        writeln!(out)?;
    }
    Ok(())
}
