//! Tests for enriched merged-log decoding and ingestion.

#![allow(clippy::missing_panics_doc)]

use super::enriched::{decode, is_enriched};
use super::file_index::FileIndex;
use crate::data::AdditionalInfos;
use crate::data::Trace;
use crate::interface::interface_file::file_handler::File;
use crate::interface::interface_types::InterfaceTrait;
use crate::interface::layer::{Layer, Layers};
use crate::interface::parse_config::FileMetadata;
use crate::interface::parser::parser_phy::PHYChannelData;

fn enriched_fixture() -> Vec<String> {
    [
        "# TRAMEX-ENRICHED 1",
        "# Cell 0x01: nr_arfcn=630328 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1",
        "# Tramex-Inputs: {\"ue\":\"ue-export.log\",\"gnb\":\"enb-export.log\",\"mme\":\"mme-export.log\",\"ue_offset_ms\":-1,\"mme_offset_ms\":0,\"event_count\":3}",
        "GNB id=17 t_ms=0 line=42 parents=2 | 23:59:59.998 [MAC] UL 019f 01 mac observation",
        "GNB id=2 t_ms=2 line=43 ue_line=12 hfn=1 ue_harq_tx=011 | 00:00:00.000 [PHY] UL 019f 01 479f 0.0 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        "MME id=9 t_ms=3 line=1 | 00:00:00.001 [Rx] FROM x a | b",
        "  indented raw continuation",
        "# TRAMEX-END",
    ]
    .iter()
    .map(|line| (*line).to_string())
    .collect()
}

fn decode_fixture() -> (FileMetadata, FileIndex, Vec<Trace>) {
    decode(&enriched_fixture()).expect("valid enriched fixture")
}

fn assert_enriched_rejected(lines: Vec<String>) {
    assert!(decode(&lines).is_err());
    let content = lines.join("\n");
    let mut file = File::new("bad.log".into(), content);
    let mut data = crate::data::Data::default();
    let result = file.get_more_data(Layers::default(), &mut data);
    assert!(result.is_err());
    assert!(data.events.is_empty());
    assert!(data.metadata.enriched.is_none());
    assert!(file.index.is_none());
}

#[test]
fn enriched_decode_ingests_manifest_forward_refs_and_raw_rows() {
    let (metadata, index, events) = decode_fixture();
    let inputs = metadata.enriched.as_ref().expect("enriched manifest");
    assert_eq!(inputs.event_count, 3);
    assert_eq!(inputs.ue, "ue-export.log");
    assert_eq!(inputs.ue_offset_ms, -1);
    assert_eq!(metadata.source, None);
    assert_eq!(metadata.dl_mu, Some(1));
    assert_eq!(index.total_count, 3);
    assert_eq!(
        index.log_metadata.iter().map(|item| item.timestamp).collect::<Vec<_>>(),
        vec![0, 2, 3]
    );
    assert_eq!(
        index
            .log_metadata
            .iter()
            .map(|item| (item.start_line, item.end_line))
            .collect::<Vec<_>>(),
        vec![(3, 4), (4, 5), (5, 7)]
    );
    assert_eq!(events.len(), 3);

    assert_eq!(events[0].timestamp, 86_399_998);
    assert_eq!(events[0].timeline_ms(), 0);
    assert_eq!(events[1].timestamp, 0);
    assert_eq!(events[1].timeline_ms(), 2);
    assert_eq!(events[2].timestamp, 1);
    assert_eq!(events[2].timeline_ms(), 3);
    assert!(!events[2].is_backbone());
    assert!(events[0].is_backbone());

    assert_eq!(
        events[0].text.as_ref().and_then(|text| text.first()).map(String::as_str),
        Some("23:59:59.998 [MAC] UL 019f 01 mac observation")
    );
    assert_eq!(
        events[2].text.as_ref().and_then(|text| text.first()).map(String::as_str),
        Some("00:00:00.001 [Rx] FROM x a | b")
    );
    assert_eq!(events[2].text.as_ref().map(|text| text.len()), Some(2));
    assert_eq!(
        events[2].text.as_ref().and_then(|text| text.get(1)).map(String::as_str),
        Some("  indented raw continuation")
    );
    assert!(matches!(events[2].layer, Layer::Other(ref tag) if tag == "Rx"));
    assert!(events[0].enriched.as_ref().is_some_and(|info| !info.raw_only));
    assert!(events[2].enriched.as_ref().is_some_and(|info| info.raw_only));
    assert!(Layers::default().is_layer_enabled(&events[2].layer));

    assert_eq!(events[0].relation.get_parent_indices(), Some(&vec![1]));
    assert_eq!(events[1].relation.get_child_indices(), Some(&vec![0]));
    let AdditionalInfos::PHYInfos(phy) = &events[1].additional_infos else {
        panic!("expected PHY information");
    };
    let PHYChannelData::Pusch { crc, ack, .. } = &phy.channel_data else {
        panic!("expected PUSCH information");
    };
    assert_eq!(*crc, Some(false));
    assert_eq!(ack.as_deref(), Some("111"));
    assert_eq!(
        events[1].enriched.as_ref().and_then(|info| info.prefix.ue_harq_tx.as_deref()),
        Some("011")
    );

    let mut data = crate::data::Data::default();
    data.events = events;
    let before_parent = data.events[0].relation.parent.clone();
    let before_child = data.events[1].relation.child.clone();
    data.invalidate_associations();
    assert_eq!(data.events[0].relation.parent, before_parent);
    assert_eq!(data.events[1].relation.child, before_child);
}

#[test]
fn enriched_decode_accepts_bom_on_first_marker() {
    let mut lines = enriched_fixture();
    lines[0] = format!("\u{feff}{}", lines[0]);
    let (metadata, _, events) = decode(&lines).expect("BOM-prefixed marker should decode");
    assert_eq!(metadata.dl_mu, Some(1));
    assert_eq!(events.len(), 3);
}

#[test]
fn enriched_file_ingestion_publishes_one_validated_batch() {
    let content = enriched_fixture().join("\r\n");
    let mut file = File::new("enriched.log".into(), content);
    let mut data = crate::data::Data::default();
    file.get_more_data(Layers::default(), &mut data)
        .expect("enriched file should decode");
    assert!(file.full_read);
    assert_eq!(file.current_log_index, 3);
    assert_eq!(file.index.as_ref().map(|index| index.total_count), Some(3));
    assert_eq!(data.events.len(), 3);
    assert!(data.metadata.enriched.is_some());
}

#[test]
fn enriched_dispatch_preserves_plain_strictness() {
    let lines = vec!["23:59:59.998 [RRC] DL 0001 01 DCCH-NR:".to_string()];
    assert!(crate::interface::interface_file::utils_file::decode_node_block(&lines, 0, false).is_err());
    let (_, raw_only) = crate::interface::interface_file::utils_file::decode_node_block(&lines, 0, true)
        .expect("raw mode should preserve malformed specialized rows");
    assert!(raw_only);
}

#[test]
fn enriched_specialized_parse_error_becomes_raw_only_row() {
    let mut lines = enriched_fixture();
    lines[3] = "GNB id=17 t_ms=0 line=42 parents=2 | 23:59:59.998 [RRC] DL 0001 01 DCCH-NR:".to_string();
    let (_, _, events) = decode(&lines).expect("malformed specialized row should be preserved raw");
    assert_eq!(events[0].layer, Layer::RRC);
    assert!(events[0].enriched.as_ref().is_some_and(|info| info.raw_only));
}

#[test]
fn enriched_rejects_bad_envelopes_and_manifests() {
    let mut unsupported = enriched_fixture();
    unsupported[0] = "# TRAMEX-ENRICHED 2".to_string();
    assert!(is_enriched(&unsupported));
    assert_enriched_rejected(unsupported);

    let mut missing_magic = enriched_fixture();
    missing_magic[0] = "# ordinary-looking leading comment".to_string();
    assert!(is_enriched(&missing_magic));
    assert_enriched_rejected(missing_magic);

    let mut missing_end = enriched_fixture();
    missing_end.pop();
    assert_enriched_rejected(missing_end);

    let mismatch = enriched_fixture()
        .into_iter()
        .map(|line| line.replace("\"event_count\":3", "\"event_count\":4"))
        .collect::<Vec<_>>();
    assert_enriched_rejected(mismatch);

    let mut malformed_source = enriched_fixture();
    malformed_source[3] = malformed_source[3].replace("GNB id=17", "BAD id=17");
    assert_enriched_rejected(malformed_source);

    let mut malformed_metadata = enriched_fixture();
    malformed_metadata[3] = malformed_metadata[3].replace("parents=2", "parents=2 parents=2");
    assert_enriched_rejected(malformed_metadata);
}

#[test]
fn enriched_rejects_duplicate_dangling_self_and_cyclic_links() {
    let mut duplicate_ids = enriched_fixture();
    duplicate_ids[4] = duplicate_ids[4].replace("GNB id=2", "GNB id=17");
    assert_enriched_rejected(duplicate_ids);

    let mut duplicate_observations = enriched_fixture();
    duplicate_observations[4] = duplicate_observations[4].replace("line=43", "line=42");
    assert_enriched_rejected(duplicate_observations);

    let mut dangling = enriched_fixture();
    dangling[3] = dangling[3].replace("parents=2", "parents=99");
    assert_enriched_rejected(dangling);

    let mut self_link = enriched_fixture();
    self_link[3] = self_link[3].replace("parents=2", "parents=17");
    assert_enriched_rejected(self_link);

    let mut cyclic = enriched_fixture();
    cyclic[4] = cyclic[4].replace("ue_harq_tx=011", "ue_harq_tx=011 parents=17");
    assert_enriched_rejected(cyclic);
}

#[test]
fn enriched_feedback_link_resolves_with_hfn_slot_and_k1() {
    let lines = [
        "# TRAMEX-ENRICHED 1",
        "# Cell 0x01: nr_arfcn=630328 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1",
        "# Tramex-Inputs: {\"ue\":\"ue.log\",\"gnb\":\"gnb.log\",\"mme\":\"mme.log\",\"ue_offset_ms\":0,\"mme_offset_ms\":0,\"event_count\":3}",
        "GNB id=1 t_ms=0 line=10 | 00:00:00.000 [MAC] UL 019f 01 mac observation",
        "GNB id=2 t_ms=1 line=11 ue_line=20 hfn=0 ue_crc=OK | 00:00:00.000 [PHY] DL 019f 01 479f 0.0 PDSCH: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len=10 mod=2 rv_idx=0 cr=0.5 retx=0",
        "GNB id=3 t_ms=3 line=12 ue_line=21 hfn=0 ue_harq_tx=011 feedback_for=2 | 00:00:00.001 [PHY] UL 019f 01 479f 0.2 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        "# TRAMEX-END",
    ]
    .iter()
    .map(|line| (*line).to_string())
    .collect::<Vec<_>>();
    let (_, _, events) = decode(&lines).expect("valid feedback fixture");
    assert_eq!(
        events[2].enriched.as_ref().map(|info| info.feedback_indices.clone()),
        Some(vec![1])
    );

    let mut bad_timing = lines.clone();
    bad_timing[5] = bad_timing[5].replace(" 0.2 PUSCH:", " 0.3 PUSCH:");
    assert!(decode(&bad_timing).is_err());
}

#[test]
fn enriched_rejects_invalid_hfn_and_feedback() {
    let mut invalid_hfn = enriched_fixture();
    invalid_hfn[4] = invalid_hfn[4].replace("hfn=1", "hfn=999999999");
    assert_enriched_rejected(invalid_hfn);

    let mut invalid_feedback = enriched_fixture();
    invalid_feedback[4] = invalid_feedback[4].replace("ue_harq_tx=011", "ue_harq_tx=011 feedback_for=17");
    assert_enriched_rejected(invalid_feedback);
}

fn feedback_fixture(feedback_prefix: &str, feedback_header: &str, target_ue_line: bool) -> Vec<String> {
    let target_ref = if target_ue_line { "ue_line=20 " } else { "" };
    [
        "# TRAMEX-ENRICHED 1".to_string(),
        "# Cell 0x01: nr_arfcn=630328 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1".to_string(),
        "# Tramex-Inputs: {\"ue\":\"ue.log\",\"gnb\":\"gnb.log\",\"mme\":\"mme.log\",\"ue_offset_ms\":0,\"mme_offset_ms\":0,\"event_count\":3}".to_string(),
        "GNB id=1 t_ms=0 line=10 | 00:00:00.000 [MAC] UL 019f 01 mac observation".to_string(),
        format!("GNB id=2 t_ms=1 line=11 {target_ref}hfn=0 | 00:00:00.000 [PHY] DL 019f 01 479f 0.0 PDSCH: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len=10 mod=2 rv_idx=0 cr=0.5 retx=0"),
        format!("{feedback_prefix} | {feedback_header}"),
        "# TRAMEX-END".to_string(),
    ].to_vec()
}

#[test]
fn enriched_feedback_accepts_confirmed_cross_source_rnti_pair() {
    let lines = feedback_fixture(
        "UE id=3 t_ms=3 line=30 hfn=0 feedback_for=2",
        "00:00:00.001 [PHY] UL 0001 00 479f 0.2 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        true,
    );
    let (_, _, events) = decode(&lines).expect("cross-source feedback with confirmed RNTI should decode");
    assert_eq!(
        events[2].enriched.as_ref().map(|info| info.feedback_indices.clone()),
        Some(vec![1])
    );

    let missing = feedback_fixture(
        "UE id=3 t_ms=3 line=30 hfn=0 feedback_for=2",
        "00:00:00.001 [PHY] UL 0001 00 479f 0.2 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        false,
    );
    assert!(decode(&missing).is_err());

    let different = feedback_fixture(
        "UE id=3 t_ms=3 line=30 hfn=0 feedback_for=2",
        "00:00:00.001 [PHY] UL 0001 00 479e 0.2 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        true,
    );
    assert!(decode(&different).is_err());
}

#[test]
fn enriched_feedback_rejects_overflowing_k1() {
    let mut lines = feedback_fixture(
        "UE id=3 t_ms=3 line=30 hfn=0 feedback_for=2",
        "00:00:00.001 [PHY] UL 0001 00 479f 0.2 PUSCH: harq=0 prb=3 symb=0:14 crc=FAIL ack=111",
        true,
    );
    lines[4] = lines[4].replace("k1=2", "k1=18446744073709551615");
    assert!(decode(&lines).is_err());
}

#[test]
fn enriched_decode_preserves_bare_prod_json_roots() {
    let lines = [
        "# TRAMEX-ENRICHED 1",
        "# Tramex-Inputs: {\"ue\":\"ue.log\",\"gnb\":\"gnb.log\",\"mme\":\"mme.log\",\"ue_offset_ms\":0,\"mme_offset_ms\":0,\"event_count\":2}",
        "UE id=1 t_ms=0 line=10 | 12:00:00.000 [PROD] IP-SIM",
        "{",
        "  \"key\": 1",
        "}",
        "{",
        "  \"key\": 2",
        "}",
        "UE id=2 t_ms=1 line=11 | 12:00:00.001 [IMS] next",
        "# TRAMEX-END",
    ]
    .iter()
    .map(|line| (*line).to_string())
    .collect::<Vec<_>>();
    let (_, index, events) = decode(&lines).expect("PROD continuations are part of the raw event");
    assert_eq!(events.len(), 2);
    assert_eq!(index.total_count, 2);
    assert_eq!(events[0].text.as_ref().map(Vec::len), Some(7));
    assert_eq!(
        events[0].text.as_ref().and_then(|text| text.get(1)).map(String::as_str),
        Some("{")
    );
    assert_eq!(
        events[0].text.as_ref().and_then(|text| text.get(4)).map(String::as_str),
        Some("{")
    );
    assert_eq!(
        events[1].text.as_ref().and_then(|text| text.first()).map(String::as_str),
        Some("12:00:00.001 [IMS] next")
    );
}
