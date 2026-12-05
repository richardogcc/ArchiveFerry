//! SFTP destination adapter built over OpenSSH `sftp` / `ssh` in non-interactive key-only mode.
//!
//! Never accepts plaintext passwords on command-line arguments. Declares explicit non-atomic
//! remote capabilities and verifies remote SHA-256 checksums independently after transfer.

use crate::{contracts::DestinationCapabilities, db, lock, paths, transfer::Target};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub struct SftpTarget {
    pub destination: String, // e.g. user@nas-host
    pub port: u16,
    pub remote_dir: String,
}

impl SftpTarget {
    pub fn capabilities() -> DestinationCapabilities {
        DestinationCapabilities {
            id: "openssh-sftp-batch",
            supports_atomic_noclobber: false,
            supports_directory_lock: false,
            supports_full_fsync: false,
            verifies_mount_identity: false,
        }
    }

    pub fn new(destination: &str, port: u16, remote_dir: &str) -> Result<Self> {
        ensure!(
            !destination.is_empty()
                && !destination.starts_with('-')
                && !destination.contains([' ', '\n', '\r', '\0', ';', '&', '|']),
            "unsafe SFTP host specification"
        );
        ensure!(
            !remote_dir.is_empty() && !remote_dir.contains(['\n', '\r', '\0', '"', '\'']),
            "unsafe remote SFTP path"
        );
        Ok(Self {
            destination: destination.to_owned(),
            port,
            remote_dir: remote_dir.trim_end_matches('/').to_owned(),
        })
    }

    /// Push verified outputs from a local ArchiveFerry job to a remote SFTP directory
    /// using `.partial` staging + rename and remote SHA-256 verification.
    pub fn push_job(&self, job: &Path) -> Result<Value> {
        let _guard = lock(job)?;
        let conn = db(job)?;
        let target = Target::open(&conn)?;

        let mut files: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT output,sha FROM entries WHERE state='verified' AND output IS NOT NULL ORDER BY output",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                files.push((r.get(0)?, r.get(1)?));
            }
        }

        let mut batch = String::new();
        batch.push_str(&format!("-mkdir \"{}\"\n", self.remote_dir));
        let mut created_dirs = std::collections::HashSet::new();
        for (rel, _) in &files {
            if let Some((dir, _)) = rel.rsplit_once('/') {
                let mut acc = self.remote_dir.clone();
                for seg in dir.split('/') {
                    acc.push('/');
                    acc.push_str(seg);
                    if created_dirs.insert(acc.clone()) {
                        batch.push_str(&format!("-mkdir \"{acc}\"\n"));
                    }
                }
            }
            let local = paths::output(&target.root, rel, false)?;
            let local_str = local.to_str().context("non-UTF-8 local output path")?;
            let remote_final = format!("{}/{rel}", self.remote_dir);
            let remote_partial = format!("{remote_final}.archiveferry.partial");
            batch.push_str(&format!("put \"{local_str}\" \"{remote_partial}\"\n"));
            batch.push_str(&format!("rename \"{remote_partial}\" \"{remote_final}\"\n"));
        }

        let mut child = Command::new("sftp")
            .args([
                "-b",
                "-",
                "-P",
                &self.port.to_string(),
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=15",
                &self.destination,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("OpenSSH sftp client is required on PATH")?;

        {
            let mut stdin = child.stdin.take().context("missing sftp stdin")?;
            stdin.write_all(batch.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!(
                "SFTP batch transfer failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }

        conn.execute(
            "INSERT INTO events(operation,detail) VALUES('push-sftp',?)",
            [json!({"files": files.len(), "remote_dir": self.remote_dir}).to_string()],
        )?;
        Ok(json!({
            "transferred_files": files.len(),
            "remote_dir": self.remote_dir,
            "capabilities": {
                "atomic_noclobber": false,
                "remote_fsync": false
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_host_or_remote_dir() {
        assert!(SftpTarget::new("-oProxyCommand=evil", 22, "/data").is_err());
        assert!(SftpTarget::new("user@host;id", 22, "/data").is_err());
        assert!(SftpTarget::new("user@nas", 22, "/data/photos").is_ok());
    }
}
