use crate::db;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Jsonl,
    Sha256,
    Csv,
    Markdown,
    Html,
}

pub fn status(job: &Path) -> Result<Value> {
    let c = db(job)?;
    let (destination, ready, account, engine): (String, bool, String, String) = c.query_row(
        "SELECT destination,ready,account,engine FROM job",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let mut summary = c.query_row(
        "SELECT count(*),
                count(output),
                coalesce(sum(size),0),
                count(*) FILTER(WHERE state='verified'),
                count(*) FILTER(WHERE state='failed'),
                count(*) FILTER(WHERE kind='sidecar' AND media_id IS NULL),
                count(*) FILTER(WHERE kind IN ('photo','video') AND size=0),
                count(*) FILTER(WHERE state='quarantine'),
                count(*) FILTER(WHERE kind='photo'),
                count(*) FILTER(WHERE kind='video'),
                count(*) FILTER(WHERE kind='album'),
                count(*) FILTER(WHERE kind='sidecar')
         FROM entries",
        [],
        |r| {
            Ok(json!({
                "entries": r.get::<_, i64>(0)?,
                "planned_files": r.get::<_, i64>(1)?,
                "source_bytes": r.get::<_, i64>(2)?,
                "verified_files": r.get::<_, i64>(3)?,
                "failed_files": r.get::<_, i64>(4)?,
                "unresolved_sidecars": r.get::<_, i64>(5)?,
                "zero_byte_media": r.get::<_, i64>(6)?,
                "quarantined_entries": r.get::<_, i64>(7)?,
                "photos": r.get::<_, i64>(8)?,
                "videos": r.get::<_, i64>(9)?,
                "albums": r.get::<_, i64>(10)?,
                "sidecars": r.get::<_, i64>(11)?
            }))
        },
    )?;
    let (physical, needed, repeated): (i64, i64, i64) = c.query_row(
        "SELECT count(*),coalesce(sum(size),0),coalesce(sum(n-1),0)
         FROM (SELECT min(size) size,count(*) n FROM entries WHERE output IS NOT NULL GROUP BY output)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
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
    let available = fs2::available_space(&destination).ok();
    let space_sufficient =
        available.map(|avail| avail >= u64::try_from(needed).unwrap_or(u64::MAX));
    let last: Option<String> = c.query_row(
        "SELECT (SELECT operation||': '||detail FROM events ORDER BY rowid DESC LIMIT 1)",
        [],
        |r| r.get(0),
    )?;
    Ok(json!({
        "schema": 1,
        "engine": engine,
        "account": account,
        "plan_ready": ready,
        "counts": summary,
        "destination_available_bytes": available,
        "space_sufficient": space_sufficient,
        "latest_event": last
    }))
}

fn redact_token(label: &str, value: &str) -> String {
    let hex = blake3::hash(value.as_bytes()).to_hex();
    format!("redacted:{label}:{}", &hex[..12])
}

/// Escape a CSV cell according to RFC 4180 and neutralize spreadsheet formula injection
/// (leading `=`, `+`, `-`, `@`, `\t`, `\r`).
pub(crate) fn csv_cell(raw: &str) -> String {
    let safe = if raw.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{raw}")
    } else {
        raw.to_owned()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

pub(crate) fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => (),
            c => out.push(c),
        }
    }
    out
}

fn md_escape(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('`', "\\`")
        .replace(['\n', '\r'], " ")
}

struct ReportRow {
    id: i64,
    account: String,
    part: String,
    path: String,
    ordinal: i64,
    kind: String,
    bytes: i64,
    sha256: String,
    blake3: String,
    output: Option<String>,
    state: String,
    sidecar_match: Option<String>,
    media_id: Option<i64>,
    capture_epoch_utc: Option<i64>,
    error: Option<String>,
    title: Option<String>,
}

/// Stream a SQLite snapshot so large inventories do not become one in-memory JSON array.
pub fn report(job: &Path, out: impl Write, checksums: bool) -> Result<()> {
    report_with_options(
        job,
        out,
        if checksums {
            ReportFormat::Sha256
        } else {
            ReportFormat::Jsonl
        },
        false,
    )
}

pub fn report_with_options(
    job: &Path,
    mut out: impl Write,
    format: ReportFormat,
    redact: bool,
) -> Result<()> {
    let mut c = db(job)?;
    let tx = c.transaction()?;
    let (raw_account, ready, engine): (String, bool, String) =
        tx.query_row("SELECT account,ready,engine FROM job", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    ensure!(
        ready,
        "incomplete inventory; use status to inspect planning errors"
    );
    let account = if redact {
        redact_token("account", &raw_account)
    } else {
        raw_account
    };

    if format == ReportFormat::Sha256 {
        let mut stmt = tx.prepare(
            "SELECT sha,output FROM entries WHERE output IS NOT NULL GROUP BY sha,output ORDER BY output",
        )?;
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

    let read_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ReportRow> {
        let part: String = r.get(1)?;
        let path: String = r.get(2)?;
        let output: Option<String> = r.get(8)?;
        let error: Option<String> = r.get(13)?;
        let title: Option<String> = r.get(14)?;
        Ok(ReportRow {
            id: r.get(0)?,
            account: account.clone(),
            part: if redact {
                redact_token("part", &part)
            } else {
                part
            },
            path: if redact {
                redact_token("path", &path)
            } else {
                path
            },
            ordinal: r.get(3)?,
            kind: r.get(4)?,
            bytes: r.get(5)?,
            sha256: r.get(6)?,
            blake3: r.get(7)?,
            output: output.map(|o| {
                if redact {
                    redact_token("output", &o)
                } else {
                    o
                }
            }),
            state: r.get(9)?,
            sidecar_match: r.get(10)?,
            media_id: r.get(11)?,
            capture_epoch_utc: r.get(12)?,
            error: error.map(|e| if redact { redact_token("error", &e) } else { e }),
            title: title.map(|t| if redact { redact_token("title", &t) } else { t }),
        })
    };

    let mut stmt = tx.prepare(
        "SELECT e.id,p.path,e.path,e.ordinal,e.kind,e.size,e.sha,e.blake,e.output,e.state,e.relation,e.media_id,e.captured,e.error,e.title
         FROM entries e JOIN parts p ON e.part=p.id ORDER BY e.id",
    )?;

    match format {
        ReportFormat::Jsonl => {
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let row = read_row(r)?;
                let record = json!({
                    "schema": 1,
                    "id": row.id,
                    "account": row.account,
                    "part": row.part,
                    "path": row.path,
                    "ordinal": row.ordinal,
                    "kind": row.kind,
                    "bytes": row.bytes,
                    "sha256": row.sha256,
                    "blake3": row.blake3,
                    "output": row.output,
                    "state": row.state,
                    "sidecar_match": row.sidecar_match,
                    "media_id": row.media_id,
                    "capture_epoch_utc": row.capture_epoch_utc,
                    "error": row.error,
                    "title": row.title
                });
                serde_json::to_writer(&mut out, &record)?;
                writeln!(out)?;
            }
        }
        ReportFormat::Csv => {
            writeln!(
                out,
                "id,account,part,path,ordinal,kind,bytes,sha256,blake3,output,state,sidecar_match,media_id,capture_epoch_utc,error,title"
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let row = read_row(r)?;
                let fields = [
                    row.id.to_string(),
                    csv_cell(&row.account),
                    csv_cell(&row.part),
                    csv_cell(&row.path),
                    row.ordinal.to_string(),
                    csv_cell(&row.kind),
                    row.bytes.to_string(),
                    csv_cell(&row.sha256),
                    csv_cell(&row.blake3),
                    csv_cell(row.output.as_deref().unwrap_or("")),
                    csv_cell(&row.state),
                    csv_cell(row.sidecar_match.as_deref().unwrap_or("")),
                    row.media_id.map_or(String::new(), |v| v.to_string()),
                    row.capture_epoch_utc
                        .map_or(String::new(), |v| v.to_string()),
                    csv_cell(row.error.as_deref().unwrap_or("")),
                    csv_cell(row.title.as_deref().unwrap_or("")),
                ];
                writeln!(out, "{}", fields.join(","))?;
            }
        }
        ReportFormat::Markdown => {
            let (total, verified, failed, unresolved): (i64, i64, i64, i64) = tx.query_row(
                "SELECT count(*),
                        count(*) FILTER(WHERE state='verified'),
                        count(*) FILTER(WHERE state='failed'),
                        count(*) FILTER(WHERE kind='sidecar' AND media_id IS NULL)
                 FROM entries",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            writeln!(out, "# ArchiveFerry Migration Report\n")?;
            writeln!(out, "- **Engine:** `{}`", md_escape(&engine))?;
            writeln!(out, "- **Account:** `{}`", md_escape(&account))?;
            writeln!(out, "- **Redacted:** `{redact}`")?;
            writeln!(out, "- **Total entries:** `{total}`")?;
            writeln!(out, "- **Verified files:** `{verified}`")?;
            writeln!(out, "- **Failed files:** `{failed}`")?;
            writeln!(out, "- **Unresolved sidecars:** `{unresolved}`\n")?;
            writeln!(
                out,
                "| ID | Kind | State | Sidecar Match | Bytes | Path | Output | Error |"
            )?;
            writeln!(out, "|---:|---|---|---|---:|---|---|---|")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let row = read_row(r)?;
                writeln!(
                    out,
                    "| {} | {} | {} | {} | {} | `{}` | `{}` | {} |",
                    row.id,
                    md_escape(&row.kind),
                    md_escape(&row.state),
                    md_escape(row.sidecar_match.as_deref().unwrap_or("-")),
                    row.bytes,
                    md_escape(&row.path),
                    md_escape(row.output.as_deref().unwrap_or("-")),
                    md_escape(row.error.as_deref().unwrap_or("-"))
                )?;
            }
        }
        ReportFormat::Html => {
            let (total, verified, failed, unresolved): (i64, i64, i64, i64) = tx.query_row(
                "SELECT count(*),
                        count(*) FILTER(WHERE state='verified'),
                        count(*) FILTER(WHERE state='failed'),
                        count(*) FILTER(WHERE kind='sidecar' AND media_id IS NULL)
                 FROM entries",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            writeln!(
                out,
                "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>ArchiveFerry Report</title>\
<style>body{{font-family:system-ui,sans-serif;margin:2rem;color:#111;background:#fafafa}}\
table{{border-collapse:collapse;width:100%;font-size:0.9rem}}th,td{{border:1px solid #d4d4d8;padding:0.4rem 0.6rem;text-align:left}}\
th{{background:#133b42;color:#f6e8cd}}.fail{{background:#fee2e2}}.ok{{background:#dcfce7}}code{{font-family:ui-monospace,monospace}}</style>\
</head><body><h1>ArchiveFerry Migration Report</h1>"
            )?;
            writeln!(
                out,
                "<p><strong>Engine:</strong> <code>{}</code> &middot; <strong>Account:</strong> <code>{}</code> &middot; \
<strong>Total:</strong> {total} &middot; <strong>Verified:</strong> {verified} &middot; \
<strong>Failed:</strong> {failed} &middot; <strong>Unresolved sidecars:</strong> {unresolved}</p>",
                html_escape(&engine),
                html_escape(&account)
            )?;
            writeln!(
                out,
                "<table><thead><tr><th>ID</th><th>Kind</th><th>State</th><th>Sidecar Match</th><th>Bytes</th><th>Path</th><th>Output</th><th>SHA-256</th><th>Error</th></tr></thead><tbody>"
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let row = read_row(r)?;
                let cls = match row.state.as_str() {
                    "failed" => " class=\"fail\"",
                    "verified" => " class=\"ok\"",
                    _ => "",
                };
                writeln!(
                    out,
                    "<tr{cls}><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><code>{}</code></td><td><code>{}</code></td><td><code>{}</code></td><td>{}</td></tr>",
                    row.id,
                    html_escape(&row.kind),
                    html_escape(&row.state),
                    html_escape(row.sidecar_match.as_deref().unwrap_or("")),
                    row.bytes,
                    html_escape(&row.path),
                    html_escape(row.output.as_deref().unwrap_or("")),
                    html_escape(&row.sha256[..16.min(row.sha256.len())]),
                    html_escape(row.error.as_deref().unwrap_or(""))
                )?;
            }
            writeln!(out, "</tbody></table></body></html>")?;
        }
        ReportFormat::Sha256 => unreachable!(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_cell_neutralizes_formulas_and_quotes_delimiters() {
        assert_eq!(csv_cell("=CMD|' /C calc'!A0"), "'=CMD|' /C calc'!A0");
        assert_eq!(csv_cell("+1+1"), "'+1+1");
        assert_eq!(csv_cell("-2+3"), "'-2+3");
        assert_eq!(csv_cell("@SUM(A1:A2)"), "'@SUM(A1:A2)");
        assert_eq!(csv_cell("a,b\"c"), "\"a,b\"\"c\"");
        assert_eq!(csv_cell("plain.jpg"), "plain.jpg");
    }

    #[test]
    fn html_escape_prevents_xss() {
        assert_eq!(
            html_escape("<script>alert(\"x\")</script>"),
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;"
        );
    }
}
