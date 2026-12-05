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
        } => {
            engine::plan(&job, &destination, &inputs, &account)?;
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
