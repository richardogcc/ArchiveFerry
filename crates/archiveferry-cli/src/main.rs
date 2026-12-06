use anyhow::{Context, Result, bail};
use archiveferry_core as engine;
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    process::{Command as ProcCommand, ExitCode},
};

#[derive(Parser)]
#[command(
    version,
    about = "Plan, copy and independently verify local media exports",
    long_about = "ArchiveFerry — Migrate everything. Lose nothing. Verify everything.\n\n\
Exit codes:\n  0   Success\n  1   Runtime or I/O error\n  2   Invalid CLI arguments\n  3   Integrity or verification failure\n  4   Lock, mount-identity, or conflict error\n  130 Operation cancelled"
)]
struct Cli {
    /// Optional TOML configuration file supplying defaults for plan/migrate/verify.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum SourceKindArg {
    Auto,
    GoogleTakeout,
    Local,
    ApplePhotos,
}

#[derive(Clone, Copy, ValueEnum)]
enum LayoutArg {
    YearMonth,
    YearMonthDay,
    OriginalPath,
}

impl From<LayoutArg> for engine::LayoutTemplate {
    fn from(value: LayoutArg) -> Self {
        match value {
            LayoutArg::YearMonth => Self::YearMonth,
            LayoutArg::YearMonthDay => Self::YearMonthDay,
            LayoutArg::OriginalPath => Self::OriginalPath,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ProfileArg {
    Eco,
    Balanced,
    Performance,
}

impl From<ProfileArg> for engine::ExecutionProfile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Eco => Self::Eco,
            ProfileArg::Balanced => Self::Balanced,
            ProfileArg::Performance => Self::Performance,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum AlbumModeArg {
    Manifests,
    Hardlinks,
    Copies,
}

impl From<AlbumModeArg> for engine::AlbumExportMode {
    fn from(value: AlbumModeArg) -> Self {
        match value {
            AlbumModeArg::Manifests => Self::Manifests,
            AlbumModeArg::Hardlinks => Self::Hardlinks,
            AlbumModeArg::Copies => Self::Copies,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ShellArg {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

#[derive(Subcommand)]
enum Command {
    /// Hash all input entries and persist a dry run in a new private local directory.
    #[command(visible_alias = "scan")]
    Plan {
        #[arg(long)]
        job: PathBuf,
        /// Existing dedicated destination directory (local or already mounted).
        #[arg(long)]
        destination: Option<PathBuf>,
        /// Source adapter hint (`apple-photos` reads `.photoslibrary/originals/` read-only).
        #[arg(long, value_enum, default_value = "auto")]
        source: SourceKindArg,
        /// A single export/account per job. Supply all its parts together.
        #[arg(long)]
        account: Option<String>,
        /// Share a physical output for identical bytes in the same account, date bucket and extension.
        #[arg(long)]
        consolidate_exact: bool,
        /// Library folder organization template.
        #[arg(long, value_enum)]
        template: Option<LayoutArg>,
        /// Isolate corrupt, symlinked or unsupported entries in quarantine instead of aborting planning.
        #[arg(long)]
        quarantine_errors: bool,
        /// Reuse verified outputs from an earlier job for the same account and destination (incremental migration).
        #[arg(long)]
        previous_job: Option<PathBuf>,
        #[arg(required = true, num_args = 1..)]
        inputs: Vec<PathBuf>,
    },
    /// Recheck the plan, publish unmodified bytes and verify from the destination.
    #[command(visible_alias = "resume")]
    Migrate {
        #[arg(long)]
        job: PathBuf,
        /// Checkpoint and sync batching profile.
        #[arg(long, value_enum)]
        profile: Option<ProfileArg>,
        /// Continue migrating remaining valid files if an individual entry fails, signaling partial status at exit.
        #[arg(long)]
        continue_on_error: bool,
        /// Optional bandwidth cap in MB/s for gentle NAS/network copying.
        #[arg(long)]
        max_bandwidth_mbps: Option<u64>,
        /// Print periodic migration progress lines to stderr while keeping stdout pure JSON.
        #[arg(long)]
        progress: bool,
        /// Validate entry sizes/counts before copying without re-hashing source twice (SHA-256 is still verified on the fly during copy).
        #[arg(long)]
        fast_preflight: bool,
    },
    /// Reread the destination. Source inputs can be offline.
    Verify {
        #[arg(long)]
        job: PathBuf,
        /// Number of parallel destination verification workers (1-8).
        #[arg(long)]
        workers: Option<usize>,
    },
    /// Show inventory counts and the last job event as JSON.
    Status {
        #[arg(long)]
        job: PathBuf,
    },
    /// Stream inventory records as JSONL, SHA-256 manifest, CSV, Markdown or standalone HTML.
    Report {
        #[arg(long)]
        job: PathBuf,
        #[arg(long, value_enum, default_value = "jsonl")]
        format: Format,
        /// Anonymize private host paths, filenames and titles with deterministic hashes.
        #[arg(long)]
        redact: bool,
    },
    /// Export a verified logical media and album catalog as JSON Lines.
    Catalog {
        #[arg(long)]
        job: PathBuf,
        /// Skip full destination re-verification (still checks SHA-256 of every read JSON sidecar).
        #[arg(long)]
        skip_verify: bool,
    },
    /// List unresolved sidecar conflicts and same-folder candidate media as JSON.
    Conflicts {
        #[arg(long)]
        job: PathBuf,
    },
    /// Record a manual sidecar-to-media decision, or walk through conflicts interactively.
    Resolve {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        sidecar: Option<i64>,
        #[arg(long)]
        media: Option<i64>,
        /// Interactively review unresolved sidecars on stdin/stderr.
        #[arg(long)]
        interactive: bool,
    },
    /// Create a separate JPEG derivative with a verified EXIF capture instant in UTC.
    RestoreDate {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        media: i64,
    },
    /// Batch-restore missing EXIF/IPTC/XMP/QuickTime metadata using a persistent ExifTool worker,
    /// falling back to normalized XMP sidecars for RAW and Motion Photos.
    RestoreBatch {
        #[arg(long)]
        job: PathBuf,
        /// Optional media IDs to limit restoration (defaults to all verified resolved media).
        #[arg(long)]
        media: Vec<i64>,
        /// Allow overwriting preexisting embedded tags (default preserves valid embedded metadata).
        #[arg(long)]
        overwrite_existing: bool,
    },
    /// Export a normalized XMP sidecar for any verified photo or video with a resolved sidecar.
    ExportXmp {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        media: i64,
    },
    /// Export dedicated album JSON manifests (and optional hardlinks or copies) under Albums/.
    ExportAlbums {
        #[arg(long)]
        job: PathBuf,
        #[arg(long, value_enum, default_value = "manifests")]
        mode: AlbumModeArg,
    },
    /// Inspect migrated media for Live Photo pairs, Motion Photo trailers and optional FFprobe streams.
    Inspect {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        media: Option<i64>,
    },
    /// Analyze exact duplicates, edited variants and optional non-destructive perceptual similarity.
    Dedup {
        #[arg(long)]
        job: PathBuf,
        /// Compute bounded 64-bit dHash perceptual similarity suggestions via FFmpeg (review only).
        #[arg(long)]
        perceptual: bool,
        #[arg(long, default_value_t = 6)]
        max_distance: u32,
    },
    /// Compare two jobs for the same account to classify incremental changes without auto-deleting.
    Diff {
        #[arg(long)]
        previous_job: PathBuf,
        #[arg(long)]
        job: PathBuf,
    },
    /// Upload verified media (and optional albums) to an Immich server via its documented REST API.
    /// Reads API key strictly from ARCHIVEFERRY_IMMICH_API_KEY (never CLI flags).
    PushImmich {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        url: String,
        #[arg(long)]
        create_albums: bool,
    },
    /// Transfer verified outputs to a remote host over OpenSSH SFTP (key-based auth only).
    PushSftp {
        #[arg(long)]
        job: PathBuf,
        /// Target in `user@host` format.
        #[arg(long)]
        host: String,
        #[arg(long, default_value_t = 22)]
        port: u16,
        #[arg(long)]
        remote_dir: String,
    },
    /// Stream dated job operations and review decisions as JSON Lines.
    Audit {
        #[arg(long)]
        job: PathBuf,
    },
    /// Print shell completion script for bash, zsh, fish or powershell.
    Completions {
        #[arg(value_enum)]
        shell: ShellArg,
    },
    /// Opt-in privacy-respecting check against public GitHub Releases (never auto-installs).
    CheckUpdate,
    /// Show local engine capabilities and optional metadata tools on PATH.
    Doctor,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Jsonl,
    Sha256,
    Csv,
    Markdown,
    Html,
}

impl From<Format> for engine::ReportFormat {
    fn from(value: Format) -> Self {
        match value {
            Format::Jsonl => Self::Jsonl,
            Format::Sha256 => Self::Sha256,
            Format::Csv => Self::Csv,
            Format::Markdown => Self::Markdown,
            Format::Html => Self::Html,
        }
    }
}

fn classify_exit_code(err: &anyhow::Error) -> ExitCode {
    let msg = format!("{err:#}").to_ascii_lowercase();
    if msg.contains("cancelled by user") {
        ExitCode::from(130)
    } else if msg.contains("failed verification")
        || msg.contains("sha-256 mismatch")
        || msg.contains("readback mismatch")
    {
        ExitCode::from(3)
    } else if msg.contains("lock")
        || msg.contains("job is in use")
        || msg.contains("destination identity changed")
        || msg.contains("existing output differs")
        || msg.contains("source digest changed")
        || msg.contains("source changed")
    {
        ExitCode::from(4)
    } else {
        ExitCode::from(1)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err:#}");
            classify_exit_code(&err)
        }
    }
}

fn parse_template_str(s: &str) -> Result<engine::LayoutTemplate> {
    match s {
        "year-month" => Ok(engine::LayoutTemplate::YearMonth),
        "year-month-day" => Ok(engine::LayoutTemplate::YearMonthDay),
        "original-path" => Ok(engine::LayoutTemplate::OriginalPath),
        other => bail!("unknown template {other:?} in config"),
    }
}

fn parse_profile_str(s: &str) -> Result<engine::ExecutionProfile> {
    match s {
        "eco" => Ok(engine::ExecutionProfile::Eco),
        "balanced" => Ok(engine::ExecutionProfile::Balanced),
        "performance" => Ok(engine::ExecutionProfile::Performance),
        other => bail!("unknown profile {other:?} in config"),
    }
}

fn run_interactive_resolve(job: &std::path::Path) -> Result<()> {
    let data = engine::list_conflicts(job)?;
    let conflicts = data["conflicts"].as_array().cloned().unwrap_or_default();
    if conflicts.is_empty() {
        eprintln!("No unresolved sidecar conflicts.");
        println!("{}", engine::status(job)?);
        return Ok(());
    }
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut resolved = 0usize;
    for item in conflicts {
        let sid = item["sidecar_id"].as_i64().unwrap_or(0);
        eprintln!(
            "\nSidecar #{sid} ({}): {}",
            item["relation"].as_str().unwrap_or("unknown"),
            item["path"].as_str().unwrap_or("")
        );
        if let Some(title) = item["title"].as_str() {
            eprintln!("  JSON title: {title}");
        }
        let candidates = item["candidates"].as_array().cloned().unwrap_or_default();
        if candidates.is_empty() {
            eprintln!("  No unmatched media candidates in same folder; skipping.");
            continue;
        }
        for c in &candidates {
            eprintln!(
                "  [{}] {} ({}, {} bytes)",
                c["media_id"],
                c["path"].as_str().unwrap_or(""),
                c["kind"].as_str().unwrap_or(""),
                c["bytes"]
            );
        }
        eprint!("Enter media ID to bind, 's' to skip, or 'q' to quit: ");
        io::stderr().flush()?;
        let Some(Ok(answer)) = lines.next() else {
            break;
        };
        let choice = answer.trim();
        if choice.eq_ignore_ascii_case("q") {
            break;
        }
        if choice.is_empty() || choice.eq_ignore_ascii_case("s") {
            continue;
        }
        let mid: i64 = choice.parse().context("expected numeric media ID")?;
        engine::resolve(job, sid, mid)?;
        resolved += 1;
    }
    eprintln!("Resolved {resolved} sidecar(s).");
    println!("{}", engine::status(job)?);
    Ok(())
}

fn print_completions(shell: ShellArg) {
    let cmds = "plan scan migrate resume verify status report catalog conflicts resolve restore-date restore-batch export-xmp export-albums inspect dedup diff push-immich push-sftp audit completions check-update doctor";
    match shell {
        ShellArg::Bash => println!(
            "_archiveferry() {{\n  local cur=\"${{COMP_WORDS[COMP_CWORD]}}\"\n  if [[ ${{COMP_CWORD}} -eq 1 ]]; then\n    COMPREPLY=( $(compgen -W \"{cmds}\" -- \"$cur\") )\n  fi\n}}\ncomplete -F _archiveferry archiveferry"
        ),
        ShellArg::Zsh => println!(
            "#compdef archiveferry\n_archiveferry() {{\n  local -a subcmds\n  subcmds=({cmds})\n  _describe 'command' subcmds\n}}\ncompdef _archiveferry archiveferry"
        ),
        ShellArg::Fish => {
            for c in cmds.split_whitespace() {
                println!("complete -c archiveferry -n '__fish_use_subcommand' -a '{c}'");
            }
        }
        ShellArg::Powershell => println!(
            "Register-ArgumentCompleter -Native -CommandName archiveferry -ScriptBlock {{\n  param($wordToComplete)\n  '{cmds}'.Split(' ') | Where-Object {{ $_ -like \"$wordToComplete*\" }} | ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }}\n}}"
        ),
    }
}

fn check_github_release() -> Result<()> {
    let installed = env!("CARGO_PKG_VERSION");
    let out = ProcCommand::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: ArchiveFerry-UpdateCheck",
            "https://api.github.com/repos/richardogcc/ArchiveFerry/releases",
        ])
        .output()
        .context("curl is required for check-update")?;
    if !out.status.success() {
        bail!(
            "unable to query GitHub Releases: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let releases: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let latest = releases.as_array().and_then(|arr| arr.first());
    let tag = latest
        .and_then(|r| r["tag_name"].as_str())
        .unwrap_or("unknown");
    let url = latest.and_then(|r| r["html_url"].as_str()).unwrap_or("");
    let prerelease = latest
        .and_then(|r| r["prerelease"].as_bool())
        .unwrap_or(false);
    println!(
        "{}",
        json!({
            "installed_version": installed,
            "latest_tag": tag,
            "prerelease": prerelease,
            "release_url": url,
            "update_available": tag.trim_start_matches('v') != installed,
            "telemetry_sent": false,
            "auto_install": false,
            "note": "Verify SHA-256 checksums manually before replacing your local binary; never update during an active migration."
        })
    );
    Ok(())
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let cfg = match cli.config.as_deref() {
        Some(path) => engine::AppConfig::load(path)?,
        None => engine::AppConfig::default(),
    };

    match cli.command {
        Command::Plan {
            job,
            destination,
            source,
            account,
            inputs,
            consolidate_exact,
            template,
            quarantine_errors,
            previous_job,
        } => {
            let dest = destination
                .or_else(|| cfg.destination.map(PathBuf::from))
                .context("provide --destination or set destination in --config")?;
            let acct = account
                .or(cfg.account)
                .unwrap_or_else(|| "local".to_owned());
            let consolidate = consolidate_exact || cfg.consolidate_exact.unwrap_or(false);
            let quarantine = quarantine_errors || cfg.quarantine_errors.unwrap_or(false);
            let layout = match template {
                Some(t) => t.into(),
                None => match cfg.template.as_deref() {
                    Some(s) => parse_template_str(s)?,
                    None => engine::LayoutTemplate::YearMonth,
                },
            };
            let resolved_inputs: Vec<PathBuf> = match source {
                SourceKindArg::ApplePhotos => inputs
                    .iter()
                    .map(|p| {
                        engine::adapters::apple_photos::ApplePhotosAdapter::resolve_media_root(p)
                    })
                    .collect::<Result<Vec<_>>>()?,
                SourceKindArg::Auto | SourceKindArg::GoogleTakeout | SourceKindArg::Local => inputs,
            };
            engine::plan_with_config(
                &job,
                &dest,
                &resolved_inputs,
                &acct,
                &engine::PlanOptions {
                    consolidate_exact: consolidate,
                    template: layout,
                    quarantine_errors: quarantine,
                    previous_job: previous_job.as_deref(),
                    progress: None,
                    cancel: None,
                },
            )?;
            println!("{}", engine::status(&job)?);
        }
        Command::Migrate {
            job,
            profile,
            continue_on_error,
            max_bandwidth_mbps,
            progress,
            fast_preflight,
        } => {
            let prof = match profile {
                Some(p) => p.into(),
                None => match cfg.profile.as_deref() {
                    Some(s) => parse_profile_str(s)?,
                    None => engine::ExecutionProfile::Balanced,
                },
            };
            let opts = engine::MigrateOptions {
                profile: prof,
                continue_on_error: continue_on_error || cfg.continue_on_error.unwrap_or(false),
                max_bandwidth_mbps: max_bandwidth_mbps.or(cfg.max_bandwidth_mbps),
                progress_stderr: progress,
                fast_preflight,
                cancel: None,
                progress: None,
            };
            engine::migrate_with_config(&job, &opts)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Verify { job, workers } => {
            let w = workers.or(cfg.workers).unwrap_or(1);
            engine::verify_with_workers(&job, w)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Status { job } => println!("{}", engine::status(&job)?),
        Command::Report {
            job,
            format,
            redact,
        } => engine::report_with_options(&job, io::stdout().lock(), format.into(), redact)?,
        Command::Catalog { job, skip_verify } => {
            engine::catalog_with_options(&job, io::stdout().lock(), skip_verify)?
        }
        Command::Conflicts { job } => println!("{}", engine::list_conflicts(&job)?),
        Command::Resolve {
            job,
            sidecar,
            media,
            interactive,
        } => {
            if interactive {
                run_interactive_resolve(&job)?;
            } else {
                let sid = sidecar.context("provide --sidecar or use --interactive")?;
                let mid = media.context("provide --media or use --interactive")?;
                engine::resolve(&job, sid, mid)?;
                println!("{}", engine::status(&job)?);
            }
        }
        Command::RestoreDate { job, media } => println!("{}", engine::restore_date(&job, media)?),
        Command::RestoreBatch {
            job,
            media,
            overwrite_existing,
        } => println!(
            "{}",
            engine::restore_batch(&job, &media, overwrite_existing)?
        ),
        Command::ExportXmp { job, media } => println!("{}", engine::export_xmp(&job, media)?),
        Command::ExportAlbums { job, mode } => {
            println!("{}", engine::export_albums(&job, mode.into())?)
        }
        Command::Inspect { job, media } => println!("{}", engine::inspect_job(&job, media)?),
        Command::Dedup {
            job,
            perceptual,
            max_distance,
        } => println!(
            "{}",
            engine::analyze_duplicates(&job, perceptual, max_distance)?
        ),
        Command::Diff { previous_job, job } => {
            println!("{}", engine::diff_jobs(&previous_job, &job)?)
        }
        Command::PushImmich {
            job,
            url,
            create_albums,
        } => {
            let key = std::env::var("ARCHIVEFERRY_IMMICH_API_KEY")
                .context("set ARCHIVEFERRY_IMMICH_API_KEY in the environment (never pass API keys on the command line)")?;
            println!(
                "{}",
                engine::adapters::immich::push_job_to_immich(&job, &url, key, create_albums)?
            );
        }
        Command::PushSftp {
            job,
            host,
            port,
            remote_dir,
        } => {
            let target = engine::adapters::sftp::SftpTarget::new(&host, port, &remote_dir)?;
            println!("{}", target.push_job(&job)?);
        }
        Command::Audit { job } => engine::audit(&job, io::stdout().lock())?,
        Command::Completions { shell } => print_completions(shell),
        Command::CheckUpdate => check_github_release()?,
        Command::Doctor => {
            let version = |program: &str, arg: &str| {
                ProcCommand::new(program)
                    .arg(arg)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .lines()
                            .next()
                            .map(str::to_owned)
                    })
            };
            println!(
                "{}",
                json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "os": std::env::consts::OS,
                    "arch": std::env::consts::ARCH,
                    "sqlite": "bundled",
                    "source_formats": ["directory", "zip/store", "zip/deflate", "tgz", "apple-photos-originals"],
                    "destination_adapters": ["local-fs", "mounted-smb-nfs", "immich-api", "sftp"],
                    "report_formats": ["jsonl", "sha256", "csv", "markdown", "html"],
                    "layout_templates": ["year-month", "year-month-day", "original-path"],
                    "profiles": ["eco", "balanced", "performance"],
                    "exiftool_optional": version("exiftool", "-ver"),
                    "ffprobe_optional": version("ffprobe", "-version"),
                    "ffmpeg_optional": version("ffmpeg", "-version"),
                    "sftp_optional": version("sftp", "-V"),
                    "curl_optional": version("curl", "--version")
                })
            );
        }
    }
    Ok(())
}
