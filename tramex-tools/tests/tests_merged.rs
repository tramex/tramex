//! Loading a merged log (`# TRAMEX-MERGED 1`) through the file handler into `Data`.

use std::path::PathBuf;
use tramex_tools::data::Data;
use tramex_tools::errors::TramexError;
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::{Layer, Layers};
use tramex_tools::interface::types::SourceLog;

fn load(text: &str) -> (Data, Vec<TramexError>) {
    let mut file = File::new_file_content(PathBuf::from("merged.log"), text.to_string());
    let mut data = Data::default();
    let mut errors = Vec::new();
    while !file.full_read {
        if let Err(e) = file.get_more_data(Layers::all_debug(), &mut data) {
            errors.extend(e);
        }
    }
    (data, errors)
}

const MERGED: &str = "\
# TRAMEX-MERGED 1
# Tramex-Inputs: {\"gnb\":\"gnb.log\",\"mme\":\"mme.log\",\"ue\":\"ue.log\",\"ue_offset_ms\":0,\"mme_offset_ms\":0}
# lteenb version 2026-06-12
MME line=676 | 10:34:51.135 [NAS] FROM 1a  Registration request
GNB line=20 | 10:34:51.342 [MAC] DL 0001 01 019f  LCID:1 len=30
UE line=7 | 10:34:51.343 [MAC] DL 0001 00 019f  LCID:1 len=30
\tcontinuation | with a pipe
";

#[test]
fn prefixes_are_removed_and_node_and_line_recorded() {
    let (data, errors) = load(MERGED);
    assert!(errors.is_empty(), "errors: {errors:?}");
    assert_eq!(data.events.len(), 3);

    let nodes: Vec<(Option<SourceLog>, Option<usize>)> = data
        .events
        .iter()
        .map(|trace| (trace.node(), trace.merged.as_ref().map(|merged| merged.line)))
        .collect();
    assert_eq!(
        nodes,
        vec![
            (Some(SourceLog::MME), Some(676)),
            (Some(SourceLog::ENB), Some(20)),
            (Some(SourceLog::UE), Some(7)),
        ]
    );

    let ue_text = data.events[2].text.as_ref().expect("text");
    assert_eq!(
        ue_text,
        &vec![
            "10:34:51.343 [MAC] DL 0001 00 019f  LCID:1 len=30".to_string(),
            "\tcontinuation | with a pipe".to_string(),
        ]
    );
    assert_eq!(data.events[2].layer, Layer::MAC);
    assert_eq!(data.events[0].layer, Layer::NAS);
}

#[test]
fn core_rows_without_a_parser_are_kept_as_raw_rows() {
    let text = "\
# TRAMEX-MERGED 1
MME line=676 | 10:34:51.135 [IMS] FROM 1a NAS register ack
  payload line
MME line=680 | 10:34:51.140 [N5] TO 1a something
GNB line=20 | 10:34:51.342 [MAC] DL 0001 01 019f  LCID:1 len=30
";
    let mut file = File::new_file_content(PathBuf::from("merged.log"), text.to_string());
    let mut data = Data::default();
    file.get_more_data(Layers::all_debug(), &mut data).expect("loads");
    let layers: Vec<Layer> = data.events.iter().map(|trace| trace.layer.clone()).collect();
    assert_eq!(
        layers,
        vec![Layer::Other("IMS".to_string()), Layer::Other("N5".to_string()), Layer::MAC]
    );
    assert_eq!(data.events[0].text.as_ref().map(Vec::len), Some(2));
    assert_eq!(file.index.as_ref().map(|index| index.total_count), Some(3));
}

#[test]
fn malformed_prefixes_reject_the_file() {
    let bad_rows = [
        "GNB line=20 line=21 | 10:34:51.342 [MAC] DL a",
        "GNB line=20 hfn=1 hfn=2 | 10:34:51.342 [MAC] DL a",
        "GNB hfn=1 | 10:34:51.342 [MAC] DL a",
        "GNB line=0 | 10:34:51.342 [MAC] DL a",
        "GNB line=20 junk | 10:34:51.342 [MAC] DL a",
        "GNB line=20 10:34:51.342 [MAC] DL a",
        "GNB line=20 | not a header",
    ];
    for row in bad_rows {
        let (data, errors) = load(&format!("# TRAMEX-MERGED 1\n{row}\n"));
        assert!(data.events.is_empty(), "{row}: no row should be loaded");
        assert_eq!(errors.len(), 1, "{row}: one error expected, got {errors:?}");
        assert!(
            errors[0].message.starts_with("Merged log, line 2: "),
            "{row}: {}",
            errors[0].message
        );
    }
}

#[test]
fn rows_without_a_prefix_reject_the_file() {
    let (data, errors) = load("# TRAMEX-MERGED 1\n10:34:51.342 [MAC] DL 0001 01 019f  a\n");
    assert!(data.events.is_empty());
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, "Merged log, line 2: text before the first row");

    let (data, errors) =
        load("# TRAMEX-MERGED 1\nGNB line=1 | 10:34:51.342 [MAC] DL a\n10:34:51.343 [MAC] DL 0001 01 019f  b\n");
    assert!(data.events.is_empty());
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, "Merged log, line 3: row without a node prefix");
}

#[test]
fn ordinary_logs_are_not_read_as_merged() {
    let text = "\
# lteenb version 2026-06-12
10:34:51.342 [MAC] DL 0001 01 019f  LCID:1 len=30
10:34:51.343 [IMS] FROM 1a  ignored layer
";
    let (data, _errors) = load(text);
    assert_eq!(data.events.len(), 1);
    assert_eq!(data.events[0].node(), None);
    assert!(data.events[0].is_backbone());
}

#[test]
fn body_lines_that_start_like_a_node_label_stay_in_their_row() {
    let text = "\
# TRAMEX-MERGED 1
UE line=10 | 10:34:51.023 [PROD] -  1 IP-SIM: CBR_SEND
UE capability report follows
GNB is not a prefix here | either
MME line=2 | 10:34:51.135 [NAS] FROM 1a  Registration request
";
    let (data, errors) = load(text);
    assert!(errors.is_empty(), "errors: {errors:?}");
    assert_eq!(data.events.len(), 2);
    assert_eq!(data.events[0].text.as_ref().map(Vec::len), Some(3));
}
