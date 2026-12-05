//! Lightweight TOML-subset configuration loader (zero extra dependencies).
//!
//! Supports flat key = value settings with `#` comments, strings, booleans and integers.

use anyhow::{Context, Result, bail};
use std::{fs, path::Path};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppConfig {
    pub account: Option<String>,
    pub destination: Option<String>,
    pub template: Option<String>,
    pub profile: Option<String>,
    pub consolidate_exact: Option<bool>,
    pub quarantine_errors: Option<bool>,
    pub continue_on_error: Option<bool>,
    pub workers: Option<usize>,
    pub max_bandwidth_mbps: Option<u64>,
}

impl AppConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("reading configuration file {}", path.display()))?;
        Self::parse(&raw)
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let mut cfg = Self::default();
        for (line_no, line) in raw.lines().enumerate() {
            let trimmed = strip_comment(line).trim();
            if trimmed.is_empty() || trimmed.starts_with('[') {
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                bail!("config line {}: expected key = value", line_no + 1);
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "account" => cfg.account = Some(parse_string(val, line_no + 1)?),
                "destination" => cfg.destination = Some(parse_string(val, line_no + 1)?),
                "template" => cfg.template = Some(parse_string(val, line_no + 1)?),
                "profile" => cfg.profile = Some(parse_string(val, line_no + 1)?),
                "consolidate_exact" => cfg.consolidate_exact = Some(parse_bool(val, line_no + 1)?),
                "quarantine_errors" => cfg.quarantine_errors = Some(parse_bool(val, line_no + 1)?),
                "continue_on_error" => cfg.continue_on_error = Some(parse_bool(val, line_no + 1)?),
                "workers" => {
                    cfg.workers =
                        Some(val.parse::<usize>().with_context(|| {
                            format!("config line {}: invalid workers", line_no + 1)
                        })?)
                }
                "max_bandwidth_mbps" => {
                    cfg.max_bandwidth_mbps = Some(val.parse::<u64>().with_context(|| {
                        format!("config line {}: invalid max_bandwidth_mbps", line_no + 1)
                    })?)
                }
                other => bail!("config line {}: unknown setting {other:?}", line_no + 1),
            }
        }
        Ok(cfg)
    }
}

fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '#' && !in_quotes {
            return &line[..idx];
        }
    }
    line
}

fn parse_string(val: &str, line: usize) -> Result<String> {
    if let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Ok(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
    } else if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Ok(inner.to_owned())
    } else {
        bail!("config line {line}: expected quoted string")
    }
}

fn parse_bool(val: &str, line: usize) -> Result<bool> {
    match val {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => bail!("config line {line}: expected true or false"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_toml_config() -> Result<()> {
        let cfg = AppConfig::parse(
            r#"
            # ArchiveFerry local profile
            [migration]
            account = "family"
            destination = "/Volumes/UGREEN/Photos"
            template = "year-month-day"
            profile = "balanced" # comment after value
            consolidate_exact = true
            quarantine_errors = false
            workers = 4
            max_bandwidth_mbps = 50
            "#,
        )?;
        assert_eq!(cfg.account.as_deref(), Some("family"));
        assert_eq!(cfg.template.as_deref(), Some("year-month-day"));
        assert_eq!(cfg.consolidate_exact, Some(true));
        assert_eq!(cfg.workers, Some(4));
        assert_eq!(cfg.max_bandwidth_mbps, Some(50));
        Ok(())
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(AppConfig::parse("unknown_key = true").is_err());
    }
}
