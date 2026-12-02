//! `lensym run scenario.json`: runs the scenario through `lensym-runner` with the file
//! sink and prints the `RunSummary` as JSON on stdout. No simulation logic lives here.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use clap::{Parser, Subcommand};
use lensym_proto::v1::Scenario;
use lensym_runner::{FileSink, Outcome, run};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run a scenario (protobuf canonical JSON) and write the result tables.
    Run {
        scenario: PathBuf,
        /// Master seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Number of paths (1..=1000000).
        #[arg(long, default_value_t = 100)]
        paths: u32,
        /// Output root; rows go to <out>/<run-id>/*.jsonl.
        #[arg(long, default_value = "lensym-out")]
        out: PathBuf,
        /// Run id, [A-Za-z0-9_-]; the directory must not exist yet.
        /// Default: the scenario file name without extension.
        #[arg(long)]
        run_id: Option<String>,
        /// Worker threads (0 = available parallelism).
        #[arg(long, default_value_t = 0)]
        workers: usize,
    },
}

fn main() -> ExitCode {
    match go(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn go(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let Cmd::Run {
        scenario,
        seed,
        paths,
        out,
        run_id,
        workers,
    } = cli.cmd;
    let s: Scenario = serde_json::from_str(&std::fs::read_to_string(&scenario)?)?;
    let run_id = run_id.unwrap_or_else(|| {
        scenario
            .file_stem()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    });
    let mut sink = FileSink::create(&out, &run_id)?;
    let never = AtomicBool::new(false);
    match run(&s, seed, paths, workers, &mut sink, &never, |_| {})? {
        Outcome::Completed(summary) => {
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(())
        }
        Outcome::Cancelled { .. } => Err("run cancelled".into()),
    }
}
