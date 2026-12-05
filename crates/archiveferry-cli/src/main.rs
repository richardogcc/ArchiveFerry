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
    /// Export a normalized XMP sidecar for any verified photo or video with a resolved sidecar.
    ExportXmp {
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        media: i64,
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
        } => {
            engine::plan_with_options(
                &job,
                &destination,
                &inputs,
                &account,
                consolidate_exact,
                template.into(),
            )?;
            println!("{}", engine::status(&job)?);
        }
        Command::Migrate { job, profile } => {
            engine::migrate_with_profile(&job, profile.into())?;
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
        Command::ExportXmp { job, media } => println!("{}", engine::export_xmp(&job, media)?),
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
                    "ffprobe_optional": version("ffprobe", "-version")
                })
            );
        }
    }
    Ok(())
}
