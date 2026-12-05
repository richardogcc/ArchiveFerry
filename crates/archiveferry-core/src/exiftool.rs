//! Persistent, shell-free ExifTool `-stay_open` worker with strict timeouts and output caps.

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const CMD_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

pub struct ExifToolSession {
    child: Child,
    stdin: ChildStdin,
    rx: mpsc::Receiver<Result<String>>,
    seq: u64,
    version: String,
}

impl ExifToolSession {
    /// Start a persistent ExifTool process with `-config ""` and UTF-8 filename handling.
    pub fn start() -> Result<Self> {
        let mut child = Command::new("exiftool")
            .args([
                "-config",
                "",
                "-stay_open",
                "True",
                "-@",
                "-",
                "-common_args",
                "-charset",
                "filename=utf8",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("ExifTool 12.x+ is required on PATH")?;

        let stdin = child.stdin.take().context("missing exiftool stdin")?;
        let stdout: ChildStdout = child.stdout.take().context("missing exiftool stdout")?;
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.into()));
                        break;
                    }
                }
            }
        });

        let mut session = Self {
            child,
            stdin,
            rx,
            seq: 0,
            version: String::new(),
        };
        let ver = session.exec(&["-ver"])?.trim().to_owned();
        let major = ver
            .split('.')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .context("unable to parse ExifTool version")?;
        ensure!(
            major >= 12,
            "ExifTool 12.x or newer is required (found {ver})"
        );
        session.version = ver;
        Ok(session)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Execute one bounded argument list over the persistent session.
    pub fn exec(&mut self, args: &[&str]) -> Result<String> {
        self.seq += 1;
        let sentinel = format!("{{ready{}}}", self.seq);
        for arg in args {
            ensure!(
                !arg.contains(['\n', '\r', '\0']),
                "unsafe control character in ExifTool argument"
            );
            writeln!(self.stdin, "{arg}")?;
        }
        writeln!(self.stdin, "-execute{}", self.seq)?;
        self.stdin.flush()?;

        let mut out = String::new();
        loop {
            let line = self
                .rx
                .recv_timeout(CMD_TIMEOUT)
                .context("ExifTool persistent worker timed out")??;
            if line.trim_end_matches(['\r', '\n']) == sentinel {
                return Ok(out);
            }
            out.push_str(&line);
            if out.len() > MAX_RESPONSE_BYTES {
                bail!("ExifTool response exceeded byte cap");
            }
        }
    }

    /// Read structured grouped tags (`-j -G1`) for a file path.
    pub fn read_tags(&mut self, path: &Path, tags: &[&str]) -> Result<Value> {
        let abs = std::path::absolute(path)?;
        let abs_str = abs.to_str().context("non-UTF-8 path for ExifTool")?;
        let mut args = vec!["-j", "-G1", "-n"];
        args.extend_from_slice(tags);
        args.push(abs_str);
        let raw = self.exec(&args)?;
        let parsed: Value = serde_json::from_str(&raw).context("parsing ExifTool JSON output")?;
        Ok(parsed)
    }

    /// Write tags in-place on a staging copy (`-overwrite_original`).
    pub fn write_tags(&mut self, path: &Path, tag_assignments: &[String]) -> Result<()> {
        if tag_assignments.is_empty() {
            return Ok(());
        }
        let abs = std::path::absolute(path)?;
        let abs_str = abs.to_str().context("non-UTF-8 path for ExifTool")?;
        let mut args: Vec<&str> = vec!["-overwrite_original", "-m"];
        for t in tag_assignments {
            args.push(t.as_str());
        }
        args.push(abs_str);
        let out = self.exec(&args)?;
        ensure!(
            out.contains("1 image files updated") || out.contains("1 image files unchanged"),
            "ExifTool did not confirm update: {}",
            out.trim()
        );
        Ok(())
    }
}

impl Drop for ExifToolSession {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "-stay_open\nFalse");
        let _ = self.stdin.flush();
        for _ in 0..20 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_session_reads_version_when_exiftool_present() -> Result<()> {
        if Command::new("exiftool").arg("-ver").output().is_err() {
            return Ok(());
        }
        let mut session = ExifToolSession::start()?;
        assert!(!session.version().is_empty());
        let again = session.exec(&["-ver"])?;
        assert_eq!(again.trim(), session.version());
        Ok(())
    }
}
