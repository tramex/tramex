//! `tramex-merge` command line: read three Captures, write one merged log.
#![deny(
    missing_docs,
    clippy::all,
    clippy::missing_docs_in_private_items,
    clippy::missing_errors_doc
)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tramex_merge::{CaptureInput, MergeOptions, merge};

/// Usage line printed on argument errors
const USAGE: &str = "usage: tramex-merge --ue <log> --gnb <log> --mme <log> --output <log> \
[--ue-offset-ms <n>] [--mme-offset-ms <n>]";

/// Command-line arguments
struct Args {
    /// UE Capture
    ue: PathBuf,
    /// gNB Capture
    gnb: PathBuf,
    /// Core Capture
    mme: PathBuf,
    /// Merged log to create
    output: PathBuf,
    /// Offsets
    options: MergeOptions,
}

/// Read the command-line arguments
///
/// # Errors
///
/// Fails on an unknown, missing or invalid argument
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut ue, mut gnb, mut mme, mut output) = (None, None, None, None);
    let mut options = MergeOptions::default();
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("missing value for {flag}"));
        match flag.as_str() {
            "--ue" => ue = Some(PathBuf::from(value()?)),
            "--gnb" => gnb = Some(PathBuf::from(value()?)),
            "--mme" => mme = Some(PathBuf::from(value()?)),
            "--output" => output = Some(PathBuf::from(value()?)),
            "--ue-offset-ms" => {
                options.ue_offset_ms = Some(value()?.parse().map_err(|_| "--ue-offset-ms needs an integer")?);
            }
            "--mme-offset-ms" => {
                options.mme_offset_ms = Some(value()?.parse().map_err(|_| "--mme-offset-ms needs an integer")?);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let missing = |name: &str| format!("missing {name}");
    Ok(Args {
        ue: ue.ok_or_else(|| missing("--ue"))?,
        gnb: gnb.ok_or_else(|| missing("--gnb"))?,
        mme: mme.ok_or_else(|| missing("--mme"))?,
        output: output.ok_or_else(|| missing("--output"))?,
        options,
    })
}

/// Read a whole Capture
///
/// # Errors
///
/// Fails when the file cannot be read as text
fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))
}

/// Write `text` to `output` without ever replacing an existing file or leaving a partial one:
/// write a temporary file next to it, then link it into place.
///
/// # Errors
///
/// Fails when `output` exists or cannot be written
fn write_new_file(output: &Path, text: &str) -> Result<(), String> {
    if output.exists() {
        return Err(format!("{} already exists", output.display()));
    }
    let file_name = output.file_name().ok_or("output has no file name")?.to_string_lossy();
    let temporary = output.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all()))
        .and_then(|()| fs::hard_link(&temporary, output));
    let _ = fs::remove_file(&temporary);
    result.map_err(|err| format!("cannot write {}: {err}", output.display()))
}

/// Merge the Captures named on the command line
///
/// # Errors
///
/// Fails on bad arguments, unreadable Captures or an unwritable output
fn run() -> Result<(), String> {
    let args = parse_args(std::env::args().skip(1)).map_err(|err| format!("{err}\n{USAGE}"))?;
    let (ue, gnb, mme) = (read(&args.ue)?, read(&args.gnb)?, read(&args.mme)?);
    let name = |path: &Path| path.to_string_lossy().into_owned();
    let (ue_name, gnb_name, mme_name) = (name(&args.ue), name(&args.gnb), name(&args.mme));
    let merged = merge(
        CaptureInput {
            name: &ue_name,
            text: &ue,
        },
        CaptureInput {
            name: &gnb_name,
            text: &gnb,
        },
        CaptureInput {
            name: &mme_name,
            text: &mme,
        },
        &args.options,
    )
    .map_err(|err| err.to_string())?;
    write_new_file(&args.output, &merged.text)?;
    eprintln!("{}", merged.report);
    eprintln!("wrote {}", args.output.display());
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tramex-merge: {err}");
            ExitCode::FAILURE
        }
    }
}
