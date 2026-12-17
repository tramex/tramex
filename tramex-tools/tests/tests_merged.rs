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

const MERGED_PDSCH: &str = "GNB line=1113 ue_line=7209 hfn=0 ue_cr=0.82 ue_crc=OK | 10:34:51.342 [PHY] DL 019f 01 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0";
const MERGED_PUSCH: &str = "GNB line=1235 ue_line=7247 hfn=0 ue_cr=0.86 | 10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=OK snr=26.2 epre=-90.2 ta=-0.1 ack=111";

/// Parent indices of every row after associating each Node's rows
fn parents(text: &str) -> Vec<Vec<usize>> {
    let (mut data, errors) = load(text);
    assert!(errors.is_empty(), "errors: {errors:?}");
    data.compute_all_associations(&tramex_tools::interface::association::AssociationRules::new());
    data.events
        .iter()
        .map(|trace| trace.relation.get_parent_indices().cloned().unwrap_or_default())
        .collect()
}

#[test]
fn merged_rows_keep_their_counterpart_and_extra_fields() {
    let (data, errors) = load(&format!("# TRAMEX-MERGED 1\n{MERGED_PDSCH}\n"));
    assert!(errors.is_empty(), "errors: {errors:?}");
    let trace = &data.events[0];
    assert_eq!(trace.line_in(SourceLog::ENB), Some(1113));
    assert_eq!(trace.line_in(SourceLog::UE), Some(7209));
    assert_eq!(trace.line_in(SourceLog::MME), None);
    let merged = trace.merged.as_ref().expect("merged row");
    assert_eq!(
        merged.fields,
        vec![
            ("hfn".to_string(), "0".to_string()),
            ("ue_cr".to_string(), "0.82".to_string()),
            ("ue_crc".to_string(), "OK".to_string()),
        ]
    );
}

#[test]
fn ue_rows_take_a_merged_row_as_their_carrier() {
    // Received by the UE: its MAC row comes after the PDSCH that carried it.
    let text =
        format!("# TRAMEX-MERGED 1\n{MERGED_PDSCH}\nUE line=7210 | 10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30\n");
    assert_eq!(parents(&text), vec![vec![], vec![0]]);

    // Sent by the UE: its MAC row comes before the PUSCH that carries it.
    let text =
        format!("# TRAMEX-MERGED 1\nUE line=7246 | 10:34:51.346 [MAC] UL 0001 00 479f  LCID:4 len=3\n{MERGED_PUSCH}\n");
    assert_eq!(parents(&text), vec![vec![1], vec![]]);
}

#[test]
fn ue_rows_find_their_carrier_in_the_ue_capture_order() {
    // The gNB order put the PDSCH after the UE MAC row it carried (UE lines 7209 < 7210).
    let text =
        format!("# TRAMEX-MERGED 1\nUE line=7210 | 10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30\n{MERGED_PDSCH}\n");
    assert_eq!(parents(&text), vec![vec![1], vec![]]);

    // The gNB order put the PUSCH before the UE MAC row it carries (UE lines 7246 < 7247).
    let text =
        format!("# TRAMEX-MERGED 1\n{MERGED_PUSCH}\nUE line=7246 | 10:34:51.346 [MAC] UL 0001 00 479f  LCID:4 len=3\n");
    assert_eq!(parents(&text), vec![vec![], vec![0]]);
}

#[test]
fn a_carrier_moved_by_the_gnb_order_is_not_replaced_by_its_neighbour() {
    // The UE decoded 208.1 (line 7209), then 208.2 (7211), then the MAC row of 208.2
    // (7212). The gNB logged 208.2 last: in the merged log the MAC row sits after
    // 208.1, but its carrier is 208.2.
    let other_pdsch = "GNB line=1120 ue_line=7211 hfn=0 | 10:34:51.343 [PHY] DL 019f 01 479f   208.2 PDSCH: harq=7 prb=0:2 symb=1:13 k1=6 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0";
    let text = format!(
        "# TRAMEX-MERGED 1\n{MERGED_PDSCH}\nUE line=7212 | 10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30\n{other_pdsch}\n"
    );
    assert_eq!(parents(&text), vec![vec![], vec![2], vec![]]);
}

#[test]
fn a_pusch_the_gnb_failed_to_decode_still_carries_what_the_ue_sent() {
    let failed = MERGED_PUSCH.replace("crc=OK", "crc=FAIL");
    let ue_mac = "UE line=7246 | 10:34:51.346 [MAC] UL 0001 00 479f  LCID:4 len=3";
    let gnb_mac = "GNB line=1236 | 10:34:51.350 [MAC] UL 019f 01 479f  LCID:4 len=3";
    let text = format!("# TRAMEX-MERGED 1\n{ue_mac}\n{failed}\n{gnb_mac}\n");
    // The UE sent its MAC row on it; the gNB decoded nothing from it.
    assert_eq!(parents(&text), vec![vec![1], vec![], vec![]]);
}

#[test]
fn merged_ngap_rows_keep_their_core_line_and_fields() {
    let text = "# TRAMEX-MERGED 1\nGNB line=23519 mme_line=1952 mme_stream=3 | 10:34:57.030 [NGAP] TO 01de 01a0 127.0.1.100:38412 Uplink NAS transport\n        initiatingMessage: {\n        }\n";
    let (data, errors) = load(text);
    assert!(errors.is_empty(), "errors: {errors:?}");
    let trace = &data.events[0];
    assert_eq!(trace.line_in(SourceLog::ENB), Some(23519));
    assert_eq!(trace.line_in(SourceLog::MME), Some(1952));
    assert_eq!(trace.line_in(SourceLog::UE), None);
    let merged = trace.merged.as_ref().expect("merged row");
    assert_eq!(merged.fields, vec![("mme_stream".to_string(), "3".to_string())]);
}

#[test]
fn a_ue_row_finds_its_carrier_when_the_clocks_differ() {
    // The UE's clock is 2 h 45 min 54.551 s behind the gNB's; the Merged row has the gNB's time.
    let text = |ue_time: &str| {
        format!(
            "# TRAMEX-MERGED 1\n\
             # Tramex-Inputs: {{\"gnb\":\"gnb.log\",\"mme\":null,\"mme_offset_ms\":null,\"ue\":\"ue.log\",\"ue_offset_ms\":9954551}}\n\
             {MERGED_PDSCH}\nUE line=7210 | {ue_time} [MAC] DL 0001 00 479f  LCID:1 len=30\n"
        )
    };
    // 4 ms after the PDSCH
    assert_eq!(parents(&text("07:48:56.795")), vec![vec![], vec![0]]);
    // 60 ms after it: another PDSCH, missing here, carried this row
    assert_eq!(parents(&text("07:48:56.851")), vec![Vec::<usize>::new(); 2]);
}
