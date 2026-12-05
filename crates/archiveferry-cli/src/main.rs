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
        #[arg(required=true,num_args=1..)]
        inputs: Vec<PathBuf>,
    },
    /// Recheck the plan, publish unmodified bytes and verify from the destination.
    #[command(visible_alias = "resume")]
    Migrate {
        #[arg(long)]
        job: PathBuf,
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
    /// Stream one JSON record per entry or an interoperable SHA-256 manifest.
    Report {
        #[arg(long)]
        job: PathBuf,
        #[arg(long, value_enum, default_value = "jsonl")]
        format: Format,
    },
    /// Export a verified logical media and album catalog as JSON Lines.
    Catalog {
        #[arg(long)]
        job: PathBuf,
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
    /// Create a separate baseline JPEG with a verified EXIF capture instant in UTC.
    RestoreDate {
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
#[derive(Clone, ValueEnum)]
enum Format {
    Jsonl,
    Sha256,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Plan {
            job,
            destination,
            account,
            inputs,
            consolidate_exact,
        } => {
            engine::plan_with_policy(&job, &destination, &inputs, &account, consolidate_exact)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Migrate { job } => {
            engine::migrate(&job)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Verify { job } => {
            engine::verify(&job)?;
            println!("{}", engine::status(&job)?);
        }
        Command::Status { job } => println!("{}", engine::status(&job)?),
        Command::Report { job, format } => {
            engine::report(&job, io::stdout().lock(), matches!(format, Format::Sha256))?
        }
        Command::Catalog { job } => engine::catalog(&job, io::stdout().lock())?,
        Command::Resolve {
            job,
            sidecar,
            media,
        } => {
            engine::resolve(&job, sidecar, media)?;
            println!("{}", engine::status(&job)?);
        }
        Command::RestoreDate { job, media } => println!("{}", engine::restore_date(&job, media)?),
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
                json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
            "sqlite":"bundled","source_formats":["directory","zip/store","zip/deflate","tgz"],"exiftool_optional":version("exiftool","-ver"),"ffprobe_optional":version("ffprobe","-version")})
            );
        }
    }
    Ok(())
}
