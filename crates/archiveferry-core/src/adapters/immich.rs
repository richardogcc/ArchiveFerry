//! Immich REST API destination adapter using documented endpoints (`/api/server/ping`,
//! `/api/assets`, `/api/albums`, `/api/albums/{id}/assets`).
//!
//! Security: API keys are NEVER accepted via CLI arguments (visible in `ps` / shell history).
//! Provide the key via the `ARCHIVEFERRY_IMMICH_API_KEY` environment variable.

use crate::{contracts::DestinationCapabilities, db, lock, paths, transfer::Target};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

pub struct ImmichAdapter {
    pub base_url: String,
    api_key: String,
    pub device_id: String,
}

impl ImmichAdapter {
    pub fn capabilities() -> DestinationCapabilities {
        DestinationCapabilities {
            id: "immich-rest-api-v1",
            supports_atomic_noclobber: false,
            supports_directory_lock: false,
            supports_full_fsync: false,
            verifies_mount_identity: false,
        }
    }

    pub fn new(base_url: &str, api_key: String) -> Result<Self> {
        let trimmed = base_url.trim_end_matches('/').to_owned();
        ensure!(
            trimmed.starts_with("http://") || trimmed.starts_with("https://"),
            "Immich URL must start with http:// or https://"
        );
        ensure!(!api_key.trim().is_empty(), "Immich API key is empty");
        ensure!(
            !api_key.contains(['\n', '\r', '\0']) && !trimmed.contains(['\n', '\r', '\0']),
            "unsafe control character in Immich configuration"
        );
        Ok(Self {
            base_url: trimmed,
            api_key,
            device_id: "archiveferry".to_owned(),
        })
    }

    /// Execute a bounded HTTP request via `curl --config -` so the `x-api-key` header is
    /// passed over stdin and NEVER exposed in process argument lists.
    fn curl_request(&self, extra_config: &str) -> Result<(u16, String)> {
        let mut child = Command::new("curl")
            .args([
                "-sS",
                "--max-time",
                "60",
                "--write-out",
                "\n%{http_code}",
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("curl is required for Immich API transport")?;

        {
            let mut stdin = child.stdin.take().context("missing curl stdin")?;
            writeln!(stdin, "header = \"x-api-key: {}\"", self.api_key)?;
            writeln!(stdin, "header = \"Accept: application/json\"")?;
            stdin.write_all(extra_config.as_bytes())?;
        }

        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "Immich HTTP request failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let (body, code_str) = text
            .rsplit_once('\n')
            .context("unexpected curl status format")?;
        let code: u16 = code_str
            .trim()
            .parse()
            .context("invalid HTTP status code")?;
        Ok((code, body.to_owned()))
    }

    pub fn ping(&self) -> Result<Value> {
        let cfg = format!("url = \"{}/api/server/ping\"\n", self.base_url);
        let (code, body) = self.curl_request(&cfg)?;
        ensure!(
            (200..300).contains(&code),
            "Immich ping failed with HTTP {code}: {body}"
        );
        Ok(serde_json::from_str(&body).unwrap_or_else(|_| json!({"raw": body})))
    }

    pub fn upload_asset(
        &self,
        file_path: &Path,
        device_asset_id: &str,
        iso_created: &str,
        sha256_hex: &str,
    ) -> Result<(String, String)> {
        let abs = std::path::absolute(file_path)?;
        let abs_str = abs.to_str().context("non-UTF-8 file path")?;
        ensure!(
            !abs_str.contains(['"', '\n', '\r', '\0']),
            "unsupported character in file path for curl upload"
        );
        let cfg = format!(
            "url = \"{}/api/assets\"\n\
             request = \"POST\"\n\
             header = \"x-immich-checksum: {sha256_hex}\"\n\
             form = \"assetData=@\\\"{abs_str}\\\"\"\n\
             form = \"deviceAssetId={device_asset_id}\"\n\
             form = \"deviceId={}\"\n\
             form = \"fileCreatedAt={iso_created}\"\n\
             form = \"fileModifiedAt={iso_created}\"\n",
            self.base_url, self.device_id
        );
        let (code, body) = self.curl_request(&cfg)?;
        ensure!(
            matches!(code, 200 | 201),
            "Immich upload failed with HTTP {code}: {body}"
        );
        let parsed: Value = serde_json::from_str(&body).context("invalid Immich upload JSON")?;
        let id = parsed["id"]
            .as_str()
            .context("missing asset id in Immich response")?
            .to_owned();
        let status = parsed["status"].as_str().unwrap_or("created").to_owned();
        Ok((id, status))
    }

    pub fn create_album(&self, album_name: &str, asset_ids: &[String]) -> Result<String> {
        let payload = json!({
            "albumName": album_name,
            "assetIds": asset_ids
        })
        .to_string();
        let mut temp = tempfile::NamedTempFile::new()?;
        temp.write_all(payload.as_bytes())?;
        let path_str = temp.path().to_str().context("invalid temp payload path")?;
        let cfg = format!(
            "url = \"{}/api/albums\"\n\
             request = \"POST\"\n\
             header = \"Content-Type: application/json\"\n\
             data-binary = \"@{path_str}\"\n",
            self.base_url
        );
        let (code, body) = self.curl_request(&cfg)?;
        ensure!(
            (200..300).contains(&code),
            "Immich album creation failed with HTTP {code}: {body}"
        );
        let parsed: Value = serde_json::from_str(&body)?;
        Ok(parsed["id"].as_str().unwrap_or("").to_owned())
    }
}

/// Push verified media and optional albums from an ArchiveFerry job to an Immich server.
pub fn push_job_to_immich(
    job: &Path,
    base_url: &str,
    api_key: String,
    create_albums: bool,
) -> Result<Value> {
    let client = ImmichAdapter::new(base_url, api_key)?;
    client.ping()?;

    let _guard = lock(job)?;
    let conn = db(job)?;
    let target = Target::open(&conn)?;

    struct MediaRow {
        id: i64,
        path: String,
        output: String,
        sha: String,
        iso_date: String,
    }

    let mut media_rows = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT e.id,e.path,e.output,e.sha,
                    coalesce((SELECT strftime('%Y-%m-%dT%H:%M:%SZ',s.captured,'unixepoch') FROM entries s WHERE s.media_id=e.id AND s.captured IS NOT NULL LIMIT 1), '1970-01-01T00:00:00Z')
             FROM entries e
             WHERE e.kind IN ('photo','video') AND e.state='verified' AND e.output IS NOT NULL
             ORDER BY e.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            media_rows.push(MediaRow {
                id: r.get(0)?,
                path: r.get(1)?,
                output: r.get(2)?,
                sha: r.get(3)?,
                iso_date: r.get(4)?,
            });
        }
    }

    let mut uploaded = 0usize;
    let mut duplicates = 0usize;
    let mut errors = 0usize;
    let mut immich_id_by_entry: HashMap<i64, String> = HashMap::new();
    let mut media_by_parent: HashMap<String, Vec<String>> = HashMap::new();

    for m in &media_rows {
        let full = paths::output(&target.root, &m.output, false)?;
        let device_asset_id = format!("af-{}-{}", m.id, &m.sha[..16]);
        match client.upload_asset(&full, &device_asset_id, &m.iso_date, &m.sha) {
            Ok((asset_id, status)) => {
                if status == "duplicate" {
                    duplicates += 1;
                } else {
                    uploaded += 1;
                }
                immich_id_by_entry.insert(m.id, asset_id.clone());
                let parent = m.path.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
                media_by_parent.entry(parent).or_default().push(asset_id);
            }
            Err(_) => {
                errors += 1;
            }
        }
    }

    let mut albums_created = 0usize;
    if create_albums {
        let mut stmt = conn.prepare(
            "SELECT path,output,size FROM entries WHERE kind='album' AND state='verified' AND output IS NOT NULL ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(0)?;
            let output: String = r.get(1)?;
            let size: i64 = r.get(2)?;
            if size > 1024 * 1024 {
                continue;
            }
            let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
            let Some(asset_ids) = media_by_parent.get(parent) else {
                continue;
            };
            if asset_ids.is_empty() {
                continue;
            }
            let full = paths::output(&target.root, &output, false)?;
            let mut raw = Vec::new();
            fs::File::open(full)?
                .take(1024 * 1024)
                .read_to_end(&mut raw)?;
            let v: Value = serde_json::from_slice(&raw)?;
            let title = v["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| parent.rsplit('/').next().unwrap_or("Album"));
            if client.create_album(title, asset_ids).is_ok() {
                albums_created += 1;
            }
        }
    }

    conn.execute(
        "INSERT INTO events(operation,detail) VALUES('push-immich',?)",
        [json!({
            "uploaded": uploaded,
            "duplicates": duplicates,
            "albums_created": albums_created,
            "errors": errors
        })
        .to_string()],
    )?;
    if errors > 0 {
        bail!("{errors} assets failed uploading to Immich");
    }
    Ok(json!({
        "uploaded": uploaded,
        "duplicates": duplicates,
        "albums_created": albums_created,
        "errors": errors
    }))
}
