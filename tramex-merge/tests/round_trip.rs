//! Merge Captures, then load the merged log through the Tramex file reader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tramex_merge::{CaptureInput, MergeOptions, merge};
use tramex_tools::data::Data;
use tramex_tools::interface::association::AssociationRules;
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_file::file_index::block_ranges;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::types::SourceLog;

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tramex-tools/tests").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn load(text: &str) -> Data {
    let mut file = File::new_file_content(PathBuf::from("capture.log"), text.to_string());
    let mut data = Data::default();
    while !file.full_read {
        file.get_more_data(Layers::all_debug(), &mut data)
            .expect("loads without errors");
    }
    data
}

/// Parents of every row, as original header line → parent header lines
type Links = BTreeMap<usize, Vec<usize>>;

/// Associations of one Capture loaded on its own, keyed by original line
fn links_alone(text: &str, perspective: SourceLog) -> Links {
    let mut data = load(text);
    let lines: Vec<&str> = text.lines().collect();
    let header_lines: Vec<usize> = block_ranges(&lines).iter().map(|range| range.start + 1).collect();
    assert_eq!(header_lines.len(), data.events.len(), "every block parses");
    let mut rules = AssociationRules::new();
    rules.set_perspective(perspective);
    data.compute_all_associations(&rules);
    data.events
        .iter()
        .zip(&header_lines)
        .map(|(trace, line)| {
            let parents = trace.relation.get_parent_indices().cloned().unwrap_or_default();
            (*line, parents.iter().map(|parent| header_lines[*parent]).collect())
        })
        .collect()
}

/// Associations of one Node's rows inside a merged log, keyed by original line
fn links_in_merged(data: &Data, node: SourceLog) -> Links {
    let line_of = |idx: usize| data.events[idx].merged.as_ref().expect("merged row").line;
    data.events
        .iter()
        .filter(|trace| trace.node() == Some(node))
        .map(|trace| {
            let parents = trace.relation.get_parent_indices().cloned().unwrap_or_default();
            for parent in &parents {
                assert_eq!(data.events[*parent].node(), Some(node), "a parent is from the same Node");
            }
            (
                trace.merged.as_ref().expect("merged row").line,
                parents.iter().map(|parent| line_of(*parent)).collect(),
            )
        })
        .collect()
}

#[test]
fn each_node_keeps_the_associations_of_its_own_capture() {
    // The two fixtures come from different setups (another cell). Their rows
    // never form Anchors; drop the UE cell header so the cell check lets them
    // through and only the per-Node association is tested.
    let gnb = fixture("gnb_phy_associations.log");
    let ue: String = fixture("ue_phy_associations.log")
        .lines()
        .filter(|line| !line.starts_with("# Metadata:"))
        .map(|line| format!("{line}\n"))
        .collect();
    let merged = merge(
        Some(CaptureInput {
            name: "ue.log",
            text: &ue,
        }),
        CaptureInput {
            name: "gnb.log",
            text: &gnb,
        },
        Some(CaptureInput {
            name: "mme.log",
            text: "",
        }),
        // The two fixtures were recorded at different times: overlap them.
        &MergeOptions {
            ue_offset_ms: Some(9_954_551),
            mme_offset_ms: Some(0),
        },
    )
    .expect("merge succeeds");

    let mut data = load(&merged.text);
    // Interleaving must actually happen for this test to mean anything.
    let nodes: Vec<_> = data.events.iter().filter_map(|trace| trace.node()).collect();
    assert!(
        nodes.windows(2).filter(|pair| pair[0] != pair[1]).count() > 2,
        "rows are interleaved"
    );

    data.compute_all_associations(&AssociationRules::new());

    let gnb_alone = links_alone(&gnb, SourceLog::ENB);
    assert!(
        gnb_alone.values().any(|parents| !parents.is_empty()),
        "the gNB fixture has associations"
    );
    assert_eq!(links_in_merged(&data, SourceLog::ENB), gnb_alone);

    let ue_alone = links_alone(&ue, SourceLog::UE);
    assert!(
        ue_alone.values().any(|parents| !parents.is_empty()),
        "the UE fixture has associations"
    );
    assert_eq!(links_in_merged(&data, SourceLog::UE), ue_alone);
}

#[test]
fn a_merged_row_carries_the_rows_of_both_nodes() {
    let gnb = "\
# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD rat=nr dl_mu=1 ul_mu=1
10:34:51.341 [MAC] DL 019f 01 479f  LCID:1 len=30
10:34:51.342 [PHY] DL 019f 01 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0
";
    let ue = "\
10:34:51.346 [PHY] DL 0001 00 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.82 retx=0 crc=OK
10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30
";
    let merged = merge(
        Some(CaptureInput {
            name: "ue.log",
            text: ue,
        }),
        CaptureInput {
            name: "gnb.log",
            text: gnb,
        },
        Some(CaptureInput {
            name: "mme.log",
            text: "",
        }),
        &MergeOptions {
            ue_offset_ms: Some(0),
            mme_offset_ms: Some(0),
        },
    )
    .expect("merge succeeds");
    let mut data = load(&merged.text);
    data.compute_all_associations(&AssociationRules::new());

    let lines: Vec<(Option<SourceLog>, usize)> = data
        .events
        .iter()
        .map(|trace| (trace.node(), trace.merged.as_ref().expect("merged row").line))
        .collect();
    assert_eq!(
        lines,
        vec![(Some(SourceLog::ENB), 2), (Some(SourceLog::ENB), 3), (Some(SourceLog::UE), 2)]
    );
    // The gNB sent its MAC row on the PDSCH; the UE received its MAC row from it.
    assert_eq!(data.events[0].relation.get_parent_indices().cloned(), Some(vec![1]));
    assert_eq!(data.events[2].relation.get_parent_indices().cloned(), Some(vec![1]));
}
