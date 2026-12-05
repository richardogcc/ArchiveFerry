use anyhow::Result;
use archiveferry_core as engine;
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::{io, path::PathBuf};

#[derive(Parser)]
#[command(
    version,
    about = "Plan, copy and independently verify local media exports"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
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

#[derive(Subcommand)]
enum Command {
    /// Hash all input entries and persist a dry run in a new private local directory.
    #[command(visible_alias = "scan")]
    Plan {
        #[arg(long)]
        job: PathBuf,
        /// Existing dedicated destination directory (local or already mounted).
        #[arg(long)]
        destination: PathBuf,
        /// A single export/account per job. Supply all its parts together.
        #[arg(long, default_value = "local")]
        account: String,
        /// Share a physical output for identical bytes in the same account, date bucket and extension.
        #[arg(long)]
        consolidate_exact: bool,
        /// Library folder organization template.
        #[arg(long, value_enum, default_value = "year-month")]
        template: LayoutArg,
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
        #[arg(long, value_enum, default_value = "balanced")]
        profile: ProfileArg,
        /// Continue migrating remaining valid files if an individual entry fails, signaling partial status at exit.
        #[arg(long)]
        continue_on_error: bool,
    },
    /// Reread the destination. Source inputs can be offline.
    Verify {
        #[arg(long)]
        job: PathBuf,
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
    /// Record a manual sidecar-to-media decision, preserving original evidence and planned paths.
    Resolve {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        sidecar: i64,
        #[arg(long)]
        media: i64,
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
    /// Stream dated job operations and review decisions as JSON Lines.
    Audit {
        #[arg(long)]
        job: PathBuf,
    },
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

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Plan {
            job,
            destination,
            account,
            inputs,
            consolidate_exact,
            template,
            quarantine_errors,
            previous_job,
        } => {
            engine::plan_with_config(
                &job,
                &destination,
                &inputs,
                &account,
                &engine::PlanOptions {
                    consolidate_exact,
                    template: template.into(),
                    quarantine_errors,
                    previous_job: previous_job.as_deref(),
                },
            )?;
            println!("{}", engine::status(&job)?);
        }
        Command::Migrate {
            job,
            profile,
            continue_on_error,
        } => {
            engine::migrate_with_options(&job, profile.into(), continue_on_error)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Verify { job } => {
            engine::verify(&job)?;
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
        Command::Resolve {
            job,
            sidecar,
            media,
        } => {
            engine::resolve(&job, sidecar, media)?;
            println!("{}", engine::status(&job)?);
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
        Command::Audit { job } => engine::audit(&job, io::stdout().lock())?,
        Command::Doctor => {
            let version = |program: &str, arg: &str| {
                std::process::Command::new(program)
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
                    "source_formats": ["directory", "zip/store", "zip/deflate", "tgz"],
                    "report_formats": ["jsonl", "sha256", "csv", "markdown", "html"],
                    "layout_templates": ["year-month", "year-month-day", "original-path"],
                    "profiles": ["eco", "balanced", "performance"],
                    "exiftool_optional": version("exiftool", "-ver"),
                    "ffprobe_optional": version("ffprobe", "-version"),
                    "ffmpeg_optional": version("ffmpeg", "-version")
                })
            );
        }
    }
    Ok(())
}
