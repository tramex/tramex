//! Merge the full UE, gNB and core Captures of the `tramex-tools` test fixtures
//! (`tests/full/*-export.log`).
//!
//! Slow, so ignored by default:
//! `cargo test -p tramex-merge --release --test full_export -- --ignored`.
//! The merged log goes to a fresh file in the temporary directory, which the
//! test removes; no merged output is committed.

use std::collections::BTreeMap;
use std::path::Path;

use tramex_merge::{CaptureInput, MergeOptions, merge};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tramex-tools/tests/full")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// One row of the merged log
#[derive(Debug)]
struct Row<'a> {
    /// Node label: `GNB`, `UE` or `MME`
    node: &'a str,
    /// Line of the row in its Node's Capture
    line: usize,
    /// `ue_line=` or `mme_line=` of a Merged row, with its key
    counterpart: Option<(&'a str, usize)>,
    /// The block with its prefix removed: original header, then continuation lines
    block: Vec<&'a str>,
}

/// The rows of a merged log, after its `#` header
fn rows(text: &str) -> Vec<Row<'_>> {
    let mut rows: Vec<Row<'_>> = Vec::new();
    for line in text.lines().skip_while(|line| line.starts_with('#')) {
        let prefixed = ["GNB ", "UE ", "MME "].iter().any(|label| line.starts_with(label));
        match line.split_once(" | ") {
            Some((prefix, header)) if prefixed => {
                let mut tokens = prefix.split(' ');
                let node = tokens.next().expect("a label");
                let mut row = Row {
                    node,
                    line: 0,
                    counterpart: None,
                    block: vec![header],
                };
                for (key, value) in tokens.filter_map(|token| token.split_once('=')) {
                    match key {
                        "line" => row.line = value.parse().expect("a line number"),
                        "ue_line" | "mme_line" => row.counterpart = Some((key, value.parse().expect("a line number"))),
                        _ => {}
                    }
                }
                rows.push(row);
            }
            _ => rows.last_mut().expect("a row before any continuation").block.push(line),
        }
    }
    rows
}

#[test]
#[ignore = "merges the full exports; run with --ignored"]
fn the_full_captures_merge_into_the_known_log() {
    let (ue, gnb, mme) = (fixture("ue-export.log"), fixture("enb-export.log"), fixture("mme-export.log"));
    let output = merge(
        Some(CaptureInput {
            name: "ue-export.log",
            text: &ue,
        }),
        CaptureInput {
            name: "enb-export.log",
            text: &gnb,
        },
        Some(CaptureInput {
            name: "mme-export.log",
            text: &mme,
        }),
        &MergeOptions::default(),
    )
    .expect("both clock offsets are estimated");

    // Written to a fresh path, read back as a user would open it
    let path = std::env::temp_dir().join(format!("tramex-full-export-{}.log", std::process::id()));
    assert!(!path.exists(), "{} already exists", path.display());
    std::fs::write(&path, &output.text).expect("merged log written");
    let text = std::fs::read_to_string(&path).expect("merged log read back");
    std::fs::remove_file(&path).expect("merged log removed");

    let rows = rows(&text);
    let captures: BTreeMap<&str, Vec<&str>> = [("UE", ue.lines()), ("GNB", gnb.lines()), ("MME", mme.lines())]
        .into_iter()
        .map(|(node, lines)| (node, lines.collect()))
        .collect();

    // Every retained block is identical to its Capture once its prefix is removed.
    // The fixtures end their lines with CRLF and the merged log with LF (the
    // merger writes LF), so lines are compared without their endings.
    for row in &rows {
        let capture = &captures[row.node];
        let start = row.line - 1;
        assert_eq!(
            capture.get(start..start + row.block.len()),
            Some(&row.block[..]),
            "{} line {}",
            row.node,
            row.line
        );
    }

    // The gNB order is kept
    let gnb_lines: Vec<usize> = rows.iter().filter(|row| row.node == "GNB").map(|row| row.line).collect();
    assert!(gnb_lines.is_sorted(), "gNB rows out of order");

    // The 17 known NGAP Anchors are Merged rows of NGAP PDUs: (gNB line, core line)
    let known_anchors: [(usize, usize); 17] = [
        (23519, 1952),
        (23602, 2011),
        (23627, 2035),
        (25079, 2078),
        (25148, 2225),
        (25666, 2304),
        (25858, 2344),
        (25901, 2364),
        (26000, 2457),
        (26047, 2432),
        (26115, 2661),
        (26475, 2747),
        (26538, 2901),
        (26670, 2926),
        (47710, 2968),
        (47793, 3027),
        (47818, 3051),
    ];
    let ngap_anchors: Vec<(usize, usize)> = rows
        .iter()
        .filter_map(|row| match row.counterpart {
            Some(("mme_line", core_line)) => Some((row.line, core_line)),
            _ => None,
        })
        .collect();
    assert_eq!(ngap_anchors, known_anchors);
    assert_eq!(output.report.ngap_anchors, 17);
    assert_eq!(output.report.ambiguous_pdus, 0);
    for (gnb_line, core_line) in ngap_anchors {
        assert!(captures["GNB"][gnb_line - 1].contains(" [NGAP] "), "GNB line {gnb_line}");
        assert!(captures["MME"][core_line - 1].contains(" [NGAP] "), "MME line {core_line}");
    }

    // Core-only NAS and IMS rows are kept, as core rows
    let core_rows: Vec<usize> = rows.iter().filter(|row| row.node == "MME").map(|row| row.line).collect();
    let core_only: Vec<usize> = captures["MME"]
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(" [NAS] ") || line.contains(" [IMS] "))
        .map(|(index, _)| index + 1)
        .collect();
    assert!(!core_only.is_empty());
    for line in core_only {
        assert!(core_rows.contains(&line), "MME line {line} is missing");
    }
}
