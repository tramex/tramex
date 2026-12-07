use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tempfile::NamedTempFile;
use tramex_merge::{Capture, Offsets, merge};
use tramex_tools::interface::types::SourceLog;

fn usage() -> &'static str {
    "usage: tramex-merge --gnb FILE --ue FILE --mme FILE --output FILE [--ue-offset-ms N] [--mme-offset-ms N]\nmerges offline captures; live clock synchronization is not a goal"
}

fn parse() -> Result<(PathBuf, PathBuf, PathBuf, PathBuf, Offsets), String> {
    let mut gnb = None;
    let mut ue = None;
    let mut mme = None;
    let mut output = None;
    let mut offsets = Offsets::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            return Err("non-UTF8 argument".into());
        };
        if flag == "--help" {
            println!("{}", usage());
            std::process::exit(0);
        }
        let Some(value) = args.next() else {
            return Err(format!("missing value for {flag}"));
        };
        let path = || PathBuf::from(&value);
        match flag {
            "--gnb" if gnb.is_none() => gnb = Some(path()),
            "--ue" if ue.is_none() => ue = Some(path()),
            "--mme" if mme.is_none() => mme = Some(path()),
            "--output" if output.is_none() => output = Some(path()),
            "--ue-offset-ms" if offsets.ue_ms.is_none() => {
                offsets.ue_ms = Some(value.to_str().and_then(|v| v.parse().ok()).ok_or("invalid --ue-offset-ms")?)
            }
            "--mme-offset-ms" if offsets.mme_ms.is_none() => {
                offsets.mme_ms = Some(value.to_str().and_then(|v| v.parse().ok()).ok_or("invalid --mme-offset-ms")?)
            }
            _ => return Err(format!("unknown or duplicate argument {flag}")),
        }
    }
    match (gnb, ue, mme, output) {
        (Some(g), Some(u), Some(m), Some(o)) => Ok((g, u, m, o, offsets)),
        _ => Err("missing required input or output argument".into()),
    }
}

fn read_capture(role: &'static str, source: SourceLog, path: &Path) -> Result<Capture, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {role} input: {e}"))?;
    let basename = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| format!("invalid {role} input basename"))?
        .to_owned();
    Capture::parse(source, basename, text).map_err(|e| format!("invalid {role} input: {e}"))
}

fn run() -> Result<(), String> {
    let (gnb_path, ue_path, mme_path, output, offsets) = parse().map_err(|e| format!("{e}\n{}", usage()))?;
    match std::fs::symlink_metadata(&output) {
        Ok(_) => return Err("output already exists; remove it explicitly or choose a new path".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect output path: {error}")),
    }
    let gnb = read_capture("gNB", SourceLog::ENB, &gnb_path)?;
    let ue = read_capture("UE", SourceLog::UE, &ue_path)?;
    let mme = read_capture("MME", SourceLog::MME, &mme_path)?;
    let result = merge(&gnb, &ue, &mme, offsets)?;
    let directory = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = NamedTempFile::new_in(directory).map_err(|e| format!("cannot create temporary output: {e}"))?;
    temp.as_file()
        .write_all(result.text.as_bytes())
        .map_err(|e| format!("cannot write temporary output: {e}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|e| format!("cannot synchronize temporary output: {e}"))?;
    temp.persist_noclobber(&output)
        .map_err(|error| format!("cannot publish output without overwriting: {}", error.error))?;
    let d = &result.diagnostics;
    println!(
        "output_events={} phy_pairs={} ngap_pairs={} upper_pairs={} singletons={}",
        d.output_events, d.phy_pairs, d.ngap_pairs, d.upper_pairs, d.singletons
    );
    println!("ue_offset_ms={} mme_offset_ms={}", d.ue_offset_ms, d.mme_offset_ms);
    println!(
        "gnb_events={} ue_events={} mme_events={} malformed_lines={} raw_only_rows={}",
        gnb.events.len(),
        ue.events.len(),
        mme.events.len(),
        gnb.malformed_lines + ue.malformed_lines + mme.malformed_lines,
        gnb.raw_only_rows + ue.raw_only_rows + mme.raw_only_rows
    );
    for (name, calibration) in [("ul", d.ul), ("dl", d.dl), ("core", d.core)] {
        if let Some(c) = calibration {
            println!(
                "{name}_center_ms={} {name}_support={} {name}_candidates={}",
                c.center_ms, c.support, c.candidates
            );
        }
    }
    println!(
        "ambiguous={} unresolved_radio_positions={} skipped_links={} feedback_links={} ack_disagreements={}",
        d.ambiguous_observations, d.unresolved_radio_positions, d.skipped_links, d.feedback_links, d.ack_disagreements
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tramex-merge: {error}");
            ExitCode::FAILURE
        }
    }
}
