use tramex_merge::{CaptureInput, MergeError, MergeOptions, OffsetProvenance, merge};

/// Clocks already aligned: these tests have too few PHY rows to estimate an offset
const ALIGNED: MergeOptions = MergeOptions {
    ue_offset_ms: Some(0),
    mme_offset_ms: Some(0),
};

fn capture<'a>(name: &'a str, text: &'a str) -> CaptureInput<'a> {
    CaptureInput { name, text }
}

/// The gNB cell header every gNB Capture needs (reference export values)
const GNB_CELL: &str = "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD rat=nr dl_mu=1 ul_mu=1\n";

/// A gNB Capture with [`GNB_CELL`] as its first line, so its rows start at line 2
fn gnb_capture(text: &str) -> CaptureInput<'static> {
    capture("gnb.log", Box::leak(format!("{GNB_CELL}{text}").into_boxed_str()))
}

/// Rows of the merged log, without the leading comment lines
fn body(text: &str) -> Vec<&str> {
    text.lines().skip_while(|line| line.starts_with('#')).collect()
}

#[test]
fn rows_are_prefixed_and_interleaved_around_the_gnb_order() {
    let gnb = "\
# lteenb version 2026-06-12
10:00:00.010 [RRC] UL 0001 01 019f  PUCCH: hello
10:00:00.030 [MAC] DL 0001 01 019f  something
";
    let ue = "\
# lteue version 2025-12-12
10:00:00.020 [RRC] UL 0001 00 019f  CCCH: hi
\tcontinuation line
10:00:00.040 [MAC] DL 0001 00 019f  other
";
    let mme = "\
# ltemme version 2026-06-12
10:00:00.000 [NAS] FROM 1a  Registration request
";

    let out = merge(
        Some(capture("ue.log", ue)),
        gnb_capture(gnb),
        Some(capture("mme.log", mme)),
        &ALIGNED,
    )
    .expect("merge succeeds");

    assert_eq!(out.text.lines().next(), Some("# TRAMEX-MERGED 1"));
    assert_eq!(
        body(&out.text),
        vec![
            "MME line=2 | 10:00:00.000 [NAS] FROM 1a  Registration request",
            "GNB line=3 | 10:00:00.010 [RRC] UL 0001 01 019f  PUCCH: hello",
            "UE line=2 | 10:00:00.020 [RRC] UL 0001 00 019f  CCCH: hi",
            "\tcontinuation line",
            "GNB line=4 | 10:00:00.030 [MAC] DL 0001 01 019f  something",
            "UE line=4 | 10:00:00.040 [MAC] DL 0001 00 019f  other",
        ]
    );
    assert_eq!((out.report.gnb_rows, out.report.ue_rows, out.report.mme_rows), (2, 2, 1));
}

fn merge_texts(ue: &str, gnb: &str, mme: &str, options: MergeOptions) -> Vec<String> {
    let out = merge(
        Some(capture("ue.log", ue)),
        gnb_capture(gnb),
        Some(capture("mme.log", mme)),
        &options,
    )
    .expect("merge succeeds");
    body(&out.text).into_iter().map(str::to_string).collect()
}

#[test]
fn gnb_capture_order_wins_over_its_own_timestamps() {
    // PHY rows are not logged in time order: 10.020 is logged before 10.010.
    let gnb = "\
10:00:00.020 [PHY] DL 0001 01 019f   10.0 PDSCH: a
10:00:00.010 [PHY] UL 0001 01 019f    9.12 PUSCH: b
";
    // Another RNTI: not the same transmission.
    let ue = "10:00:00.015 [PHY] DL 0001 00 4601   10.0 PDSCH: c\n";
    assert_eq!(
        merge_texts(ue, gnb, "", ALIGNED),
        vec![
            "UE line=1 hfn=0 | 10:00:00.015 [PHY] DL 0001 00 4601   10.0 PDSCH: c",
            "GNB line=2 hfn=0 | 10:00:00.020 [PHY] DL 0001 01 019f   10.0 PDSCH: a",
            "GNB line=3 hfn=0 | 10:00:00.010 [PHY] UL 0001 01 019f    9.12 PUSCH: b",
        ]
    );
}

#[test]
fn ue_capture_order_is_kept_when_its_timestamps_step_back() {
    let gnb = "10:00:00.012 [MAC] DL 0001 01 019f  g\n";
    let ue = "\
10:00:00.020 [PHY] DL 0001 00 019f   10.0 PDSCH: first
10:00:00.010 [MAC] DL 0001 00 019f  second
";
    assert_eq!(
        merge_texts(ue, gnb, "", ALIGNED),
        vec![
            "GNB line=2 | 10:00:00.012 [MAC] DL 0001 01 019f  g",
            "UE line=1 hfn=0 | 10:00:00.020 [PHY] DL 0001 00 019f   10.0 PDSCH: first",
            "UE line=2 | 10:00:00.010 [MAC] DL 0001 00 019f  second",
        ]
    );
}

#[test]
fn midnight_rollover_keeps_rows_after_midnight_last() {
    let gnb = "\
23:59:59.990 [MAC] DL 0001 01 019f  before
00:00:00.010 [MAC] DL 0001 01 019f  after
";
    let ue = "\
23:59:59.995 [MAC] DL 0001 00 019f  ue before
00:00:00.005 [MAC] DL 0001 00 019f  ue after
";
    assert_eq!(
        merge_texts(ue, gnb, "", ALIGNED),
        vec![
            "GNB line=2 | 23:59:59.990 [MAC] DL 0001 01 019f  before",
            "UE line=1 | 23:59:59.995 [MAC] DL 0001 00 019f  ue before",
            "UE line=2 | 00:00:00.005 [MAC] DL 0001 00 019f  ue after",
            "GNB line=3 | 00:00:00.010 [MAC] DL 0001 01 019f  after",
        ]
    );
}

#[test]
fn manual_offsets_shift_ue_and_core_rows() {
    let gnb = "\
10:00:00.010 [MAC] DL 0001 01 019f  g1
10:00:00.030 [MAC] DL 0001 01 019f  g2
";
    let ue = "10:00:00.000 [MAC] DL 0001 00 019f  u\n";
    let mme = "10:00:00.050 [NAS] FROM 1a  m\n";
    let options = MergeOptions {
        ue_offset_ms: Some(20),
        mme_offset_ms: Some(-45),
    };
    assert_eq!(
        merge_texts(ue, gnb, mme, options),
        vec![
            "MME line=1 | 10:00:00.050 [NAS] FROM 1a  m",
            "GNB line=2 | 10:00:00.010 [MAC] DL 0001 01 019f  g1",
            "UE line=1 | 10:00:00.000 [MAC] DL 0001 00 019f  u",
            "GNB line=3 | 10:00:00.030 [MAC] DL 0001 01 019f  g2",
        ]
    );
}

#[test]
fn crlf_input_is_copied_with_lf_line_endings() {
    let gnb = "10:00:00.010 [NGAP] TO 1a 127.0.1.1:38412 Downlink NAS transport | odd\r\n  {\r\n\t  value 1 | 2\r\n  }\r\n";
    assert_eq!(
        merge_texts("", gnb, "", ALIGNED),
        vec![
            "GNB line=2 | 10:00:00.010 [NGAP] TO 1a 127.0.1.1:38412 Downlink NAS transport | odd",
            "  {",
            "\t  value 1 | 2",
            "  }",
        ]
    );
}

#[test]
fn header_keeps_input_names_offsets_and_gnb_radio_comments_only() {
    let gnb = "\
# Logs exported on Thu Dec 03 2026
# lteenb version 2026-06-12, gcc 15.2.0
# Cell 0x01: nr_arfcn=632628 pci=500 dl_mu=1
# SSB: id=0 arfcn=631968 mu=1
# CFG=eJzdWttuGzcQ
# Metadata:{\"model\":\"ENB\"}
10:00:00.010 [MAC] DL 0001 01 019f  g
";
    let out = merge(
        Some(capture("C:/captures/ue-export.log", "")),
        capture("/home/me/enb-export.log", gnb),
        Some(capture("mme-export.log", "")),
        &MergeOptions {
            ue_offset_ms: Some(-1),
            mme_offset_ms: Some(0),
        },
    )
    .expect("merge succeeds");
    let comments: Vec<&str> = out.text.lines().take_while(|line| line.starts_with('#')).collect();
    assert_eq!(
        comments,
        vec![
            "# TRAMEX-MERGED 1",
            "# Tramex-Inputs: {\"gnb\":\"enb-export.log\",\"mme\":\"mme-export.log\",\"mme_offset_ms\":0,\"ue\":\"ue-export.log\",\"ue_offset_ms\":-1}",
            "# lteenb version 2026-06-12, gcc 15.2.0",
            "# Cell 0x01: nr_arfcn=632628 pci=500 dl_mu=1",
            "# SSB: id=0 arfcn=631968 mu=1",
        ]
    );
}

#[test]
fn lines_outside_a_timestamped_row_are_rejected() {
    let fail = |gnb: &str| {
        merge(
            Some(capture("ue.log", "")),
            capture("gnb.log", gnb),
            Some(capture("mme.log", "")),
            &ALIGNED,
        )
        .expect_err("merge fails")
        .to_string()
    };
    assert_eq!(
        fail("# comment\nstray text\n10:00:00.010 [MAC] DL 0001 01 019f  g\n"),
        "GNB capture, line 2: not part of a timestamped log row"
    );
    assert_eq!(
        fail("10:00:00.010 [MAC] DL 0001 01 019f  g\n25:00:00.000 [MAC] DL 0001 01 019f  h\n"),
        "GNB capture, line 2: not part of a timestamped log row"
    );
}

#[test]
fn unindented_body_lines_stay_in_their_block() {
    let ue = "\
10:00:00.010 [PROD] -  1 IP-SIM: CBR_SEND dst=192.168.3.1:3000
{
  \"ue_id\": 1
}
10:00:00.020 [MAC] UL 0001 00 LCID:4 len=3
";
    assert_eq!(
        merge_texts(ue, "", "", ALIGNED),
        vec![
            "UE line=1 | 10:00:00.010 [PROD] -  1 IP-SIM: CBR_SEND dst=192.168.3.1:3000",
            "{",
            "  \"ue_id\": 1",
            "}",
            "UE line=5 | 10:00:00.020 [MAC] UL 0001 00 LCID:4 len=3",
        ]
    );
}

const GNB_PDSCH: &str = "10:34:51.342 [PHY] DL 019f 01 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.91 retx=0";
const UE_PDSCH: &str = "10:34:51.346 [PHY] DL 0001 00 479f   208.1 PDSCH: harq=6 prb=0:2 symb=1:13 k1=7 CW0: tb_len=241 mod=8 rv_idx=0 cr=0.82 retx=0 crc=OK snr=32.5 epre=-85.7";
const GNB_PUSCH: &str = "10:34:51.349 [PHY] UL 019f 01 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.92 retx=0 crc=FAIL snr=26.2 epre=-90.2 ta=-0.1 ack=111";
const UE_PUSCH: &str = "10:34:51.347 [PHY] UL 0001 00 479f   208.8 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 cr=0.86 retx=0 ack=111";

#[test]
fn phy_rows_seen_by_both_nodes_become_merged_rows() {
    let gnb = format!("{GNB_PDSCH}\n{GNB_PUSCH}\n");
    let ue = format!("{UE_PDSCH}\n\tue detail\n10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30\n{UE_PUSCH}\n");
    assert_eq!(
        merge_texts(&ue, &gnb, "", ALIGNED),
        vec![
            format!("GNB line=2 ue_line=1 hfn=0 ue_cr=0.82 ue_crc=OK ue_snr=32.5 ue_epre=-85.7 | {GNB_PDSCH}"),
            "UE line=3 | 10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30".to_string(),
            format!("GNB line=3 ue_line=4 hfn=0 ue_cr=0.86 | {GNB_PUSCH}"),
        ]
    );
}

/// A PDSCH header for `rnti` at `time` and `sfn` with `prb`
fn pdsch(time: &str, node_ids: &str, rnti: &str, sfn: &str, prb: &str) -> String {
    format!("{time} [PHY] DL {node_ids} {rnti} {sfn:>7} PDSCH: harq=1 prb={prb} symb=1:13 CW0: tb_len=100 rv_idx=0")
}

#[test]
fn two_allocations_in_one_slot_each_find_their_own_counterpart() {
    let gnb = format!(
        "{}\n{}\n",
        pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"),
        pdsch("10:00:00.000", "019f 01", "479f", "100.1", "5:2")
    );
    let ue = format!(
        "{}\n{}\n",
        pdsch("10:00:00.002", "0001 00", "479f", "100.1", "5:2"),
        pdsch("10:00:00.002", "0001 00", "479f", "100.1", "0:2")
    );
    let rows = merge_texts(&ue, &gnb, "", ALIGNED);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("GNB line=2 ue_line=2 hfn=0 | "), "{}", rows[0]);
    assert!(rows[1].starts_with("GNB line=3 ue_line=1 hfn=0 | "), "{}", rows[1]);
}

#[test]
fn a_signature_seen_twice_on_one_side_is_left_unmerged() {
    let gnb = format!("{}\n", pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"));
    let twice = pdsch("10:00:00.002", "0001 00", "479f", "100.1", "0:2");
    let ue = format!("{twice}\n{twice}\n");
    let out = merge(
        Some(capture("ue.log", &ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &ALIGNED,
    )
    .expect("merge succeeds");
    assert!(body(&out.text).iter().all(|row| !row.contains("ue_line=")));
    assert_eq!(body(&out.text).len(), 3);
    assert_eq!(out.report.ambiguous_rows, 3);
    assert!(out.report.anchors_per_channel.is_empty());
}

#[test]
fn the_same_sfn_one_epoch_later_is_another_transmission() {
    // 10.24 s apart, the SFN is the same: only the epoch (hfn) tells them apart.
    let gnb = format!(
        "{}\n{}\n",
        pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"),
        pdsch("10:00:10.240", "019f 01", "479f", "100.1", "0:2")
    );
    let ue = format!("{}\n", pdsch("10:00:10.243", "0001 00", "479f", "100.1", "0:2"));
    let rows = merge_texts(&ue, &gnb, "", ALIGNED);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("GNB line=2 hfn=0 | "), "{}", rows[0]);
    assert!(rows[1].starts_with("GNB line=3 ue_line=1 hfn=1 | "), "{}", rows[1]);
}

#[test]
fn rows_further_apart_than_the_window_are_not_anchors() {
    let gnb = format!("{}\n", pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"));
    let ue = format!("{}\n", pdsch("10:00:00.030", "0001 00", "479f", "100.1", "0:2"));
    let rows = merge_texts(&ue, &gnb, "", ALIGNED);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| !row.contains("ue_line=")));
}

#[test]
fn when_anchors_cross_the_gnb_order_wins_and_ue_runs_follow_their_anchor() {
    // gNB logs slot 100.2 before 100.1; the UE logs them the other way round,
    // each followed by the MAC row it decoded from it.
    let gnb = format!(
        "{}\n{}\n10:00:00.009 [MAC] DL 019f 01 479f  gnb mac\n",
        pdsch("10:00:00.000", "019f 01", "479f", "100.2", "0:2"),
        pdsch("10:00:00.001", "019f 01", "479f", "100.1", "0:2")
    );
    let ue = format!(
        "{}\n10:00:00.003 [MAC] DL 0001 00 479f  mac of 100.1\n{}\n10:00:00.005 [MAC] DL 0001 00 479f  mac of 100.2\n",
        pdsch("10:00:00.002", "0001 00", "479f", "100.1", "0:2"),
        pdsch("10:00:00.004", "0001 00", "479f", "100.2", "0:2")
    );
    let out = merge(
        Some(capture("ue.log", &ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &ALIGNED,
    )
    .expect("merge succeeds");
    let prefixes: Vec<&str> = body(&out.text)
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default())
        .collect();
    assert_eq!(
        prefixes,
        vec![
            "GNB line=2 ue_line=3 hfn=0",
            "UE line=4",
            "GNB line=3 ue_line=1 hfn=0",
            "UE line=2",
            "GNB line=4",
        ]
    );
    assert_eq!(out.report.crossing_anchors, 1);
    assert_eq!(out.report.anchors_per_channel, vec![("PDSCH".to_string(), 2)]);
}

#[test]
fn core_rows_are_placed_by_time_whatever_the_ue_anchors() {
    let gnb = format!(
        "{}\n10:00:00.050 [MAC] DL 019f 01 479f  later\n",
        pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2")
    );
    let ue = format!("{}\n", pdsch("10:00:00.002", "0001 00", "479f", "100.1", "0:2"));
    let mme = "09:59:59.000 [NAS] FROM 1a  early\n10:00:00.020 [NGAP] TO 1a  middle\n";
    let prefixes: Vec<String> = merge_texts(&ue, &gnb, mme, ALIGNED)
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        prefixes,
        vec!["MME line=1", "GNB line=2 ue_line=1 hfn=0", "MME line=2", "GNB line=3"]
    );
}

/// Prefixes of the merged rows (before ` | `)
fn prefixes(ue: &str, gnb: &str) -> Vec<String> {
    merge_texts(ue, gnb, "", ALIGNED)
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn pdcch_pucch_and_prach_seen_by_both_nodes_become_merged_rows() {
    // Real rows from the reference exports, the UE side logged a few ms apart.
    let gnb = "\
10:34:51.035 [PHY] UL    - 01    -  176.19 PRACH: sequence_index=6 ta=5 prb=0:12 symb=2:12 snr=21.4 p=-68.9
10:34:51.305 [PHY] DL 019f 01 479f   204.5 PDCCH: ss_id=2 cce_index=14 al=2 dci=0_1 k2=4
10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=11 snr=29.5 epre=-90.3
";
    let ue = "\
10:34:51.033 [PHY] UL 0001 00    -  176.19 PRACH: sequence_index=6 prb=0:12 symb=2:12 epre=0.0
10:34:51.303 [PHY] DL 0001 00 479f   204.5 PDCCH: ss_id=2 cce_index=14 al=2 dci=0_1 k2=4
10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=10
";
    let out = merge(
        Some(capture("ue.log", ue)),
        gnb_capture(gnb),
        Some(capture("mme.log", "")),
        &ALIGNED,
    )
    .expect("merge succeeds");
    let prefixes: Vec<&str> = body(&out.text)
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default())
        .collect();
    assert_eq!(
        prefixes,
        vec![
            "GNB line=2 ue_line=1 hfn=0 ue_epre=0.0",
            "GNB line=3 ue_line=2 hfn=0",
            "GNB line=4 ue_line=3 hfn=0 ue_ack=10",
        ]
    );
    assert_eq!(
        out.report.anchors_per_channel,
        vec![("PDCCH".to_string(), 1), ("PRACH".to_string(), 1), ("PUCCH".to_string(), 1)]
    );
}

#[test]
fn a_pucch_with_another_cyclic_shift_is_another_transmission() {
    let gnb = "10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=11\n";
    let ue = "10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=5 occ=0 ack=11\n";
    assert_eq!(prefixes(ue, gnb), vec!["UE line=1 hfn=0", "GNB line=2 hfn=0"]);
}

#[test]
fn a_pucch_hopping_field_logged_by_one_node_only_does_not_prevent_the_match() {
    let gnb = "10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=1 prb=0 symb=0:14 cs=0 occ=0 ack=1\n";
    let ue = "10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=1 prb=0 prb2=105 symb=0:14 cs=0 occ=0 ack=1\n";
    assert_eq!(prefixes(ue, gnb), vec!["GNB line=2 ue_line=1 hfn=0 ue_prb2=105"]);
}

#[test]
fn repeated_pucch_and_pdcch_signatures_are_left_unmerged() {
    let pdcch = "10:34:51.305 [PHY] DL 019f 01 479f   204.5 PDCCH: ss_id=2 cce_index=2 al=2 dci=1_1";
    let pucch = "10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=3 prb=104 symb=0:14 ack=111";
    let gnb = format!("{pdcch}\n{pdcch}\n{pucch}\n");
    let ue = "\
10:34:51.303 [PHY] DL 0001 00 479f   204.5 PDCCH: ss_id=2 cce_index=2 al=2 dci=1_1
10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=3 prb=104 symb=0:14 ack=111
10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=3 prb=104 symb=0:14 ack=111
";
    let out = merge(
        Some(capture("ue.log", ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &ALIGNED,
    )
    .expect("merge succeeds");
    assert!(body(&out.text).iter().all(|row| !row.contains("ue_line=")));
    assert_eq!(out.report.ambiguous_rows, 6);
}

#[test]
fn broadcast_rows_are_never_merged() {
    let gnb = "10:34:51.025 [PHY] DL 019f 01 ffff   176.0 PDCCH: ss_id=0 cce_index=0 al=4 dci=1_0\n";
    let ue = "10:34:51.025 [PHY] DL 0001 00 ffff   176.0 PDCCH: ss_id=0 cce_index=0 al=4 dci=1_0\n";
    assert_eq!(prefixes(ue, gnb), vec!["GNB line=2 hfn=0", "UE line=1 hfn=0"]);
}

/// One gNB and one UE row of the same PDSCH or PUSCH in slot `frame.1`, the UE
/// clock `skew_ms` behind and the UE logging DL 3 ms later and UL 3 ms earlier
fn same_transmission(gnb_ms: i64, skew_ms: i64, frame: u16, direction: &str) -> (String, String) {
    let time = |ms: i64| {
        let ms = ms.rem_euclid(86_400_000);
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let (channel, ue_delay) = if direction == "DL" { ("PDSCH", 3) } else { ("PUSCH", -3) };
    let row = |node_ids: &str, ms: i64| {
        format!(
            "{} [PHY] {direction} {node_ids} 479f {frame:>5}.1 {channel}: harq=1 prb=0:2 symb=1:13 CW0: tb_len=100 rv_idx=0",
            time(ms)
        )
    };
    (row("019f 01", gnb_ms), row("0001 00", gnb_ms - skew_ms + ue_delay))
}

/// gNB and UE Captures of transmissions in `frames`, alternating DL and UL
fn skewed_captures(skew_ms: i64, frames: &[u16]) -> (String, String) {
    let (mut gnb, mut ue) = (String::new(), String::new());
    for (idx, frame) in frames.iter().enumerate() {
        let direction = if idx % 2 == 0 { "DL" } else { "UL" };
        let (gnb_row, ue_row) = same_transmission(36_000_000 + i64::from(*frame) * 10, skew_ms, *frame, direction);
        gnb.push_str(&gnb_row);
        gnb.push('\n');
        ue.push_str(&ue_row);
        ue.push('\n');
    }
    (gnb, ue)
}

#[test]
fn the_ue_clock_offset_is_estimated_from_unique_phy_rows() {
    let (gnb, ue) = skewed_captures(9_954_551, &[100, 101, 102, 103]);
    let options = MergeOptions::default();
    let out = merge(
        Some(capture("ue.log", &ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &options,
    )
    .expect("merge succeeds");
    assert_eq!(out.report.ue_offset_ms, 9_954_551);
    assert_eq!(out.report.ue_offset, OffsetProvenance::Estimated { supporting_rows: 4 });
    assert!(
        body(&out.text).iter().all(|row| row.contains("ue_line=")),
        "{:#?}",
        body(&out.text)
    );
}

#[test]
fn a_manual_offset_replaces_the_estimate() {
    let (gnb, ue) = skewed_captures(9_954_551, &[100, 101, 102, 103]);
    let options = MergeOptions {
        ue_offset_ms: Some(9_954_555),
        mme_offset_ms: Some(0),
    };
    let out = merge(
        Some(capture("ue.log", &ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &options,
    )
    .expect("merge succeeds");
    assert_eq!(out.report.ue_offset_ms, 9_954_555);
    assert_eq!(out.report.ue_offset, OffsetProvenance::Manual);
}

#[test]
fn without_an_estimate_or_a_manual_offset_the_merge_stops() {
    // Two distinct slots are not enough to trust an offset.
    let (gnb, ue) = skewed_captures(9_954_551, &[100, 101]);
    let err = merge(
        Some(capture("ue.log", &ue)),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &MergeOptions::default(),
    )
    .expect_err("no reliable offset");
    assert!(matches!(err, MergeError::NoClockOffset { .. }), "{err:?}");
    assert!(err.to_string().contains("UE↔gNB"), "{err}");
    assert!(err.to_string().contains("--ue-offset-ms"), "{err}");
}

#[test]
fn an_empty_ue_capture_needs_no_offset() {
    let (gnb, _) = skewed_captures(0, &[100]);
    let out = merge(
        Some(capture("ue.log", "")),
        gnb_capture(&gnb),
        Some(capture("mme.log", "")),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(out.report.ue_offset, OffsetProvenance::NotNeeded);
}

/// gNB cell header line of the reference export, with `pci` and `dl_mu` changed
fn gnb_cell(pci: u16, dl_mu: u8) -> String {
    format!(
        "# Cell 0x01: nr_arfcn=632628 ul_nr_arfcn=632628 pci={pci} mode=TDD rat=nr n_rb_dl=106 n_rb_ul=106 dl_mu={dl_mu} ul_mu={dl_mu} ssb_mu=1\n"
    )
}

/// UE metadata header line of the reference export, with `pci` and `dl_earfcn` changed
fn ue_cell(pci: u16, arfcn: u32) -> String {
    format!(
        "# Metadata:{{\"model\":\"UE\",\"cells\":{{\"0\":{{\"type\":\"NR\",\"pci\":{pci},\"dl_earfcn\":{arfcn},\"mode\":\"TDD\",\"n_rb_dl\":106,\"rat\":\"nr\",\"dl_mu\":1,\"ul_mu\":1,\"is_nr\":true}}}}}}\n"
    )
}

/// Merge one UE and one gNB MAC row under these cell headers
fn merge_cells(ue_header: &str, gnb_header: &str) -> Result<(), MergeError> {
    let gnb = format!("{gnb_header}10:00:00.000 [MAC] DL 019f 01 479f  g\n");
    let ue = format!("{ue_header}10:00:00.001 [MAC] DL 0001 00 479f  u\n");
    merge(
        Some(capture("ue.log", &ue)),
        capture("gnb.log", &gnb),
        Some(capture("mme.log", "")),
        &ALIGNED,
    )
    .map(|_| ())
}

#[test]
fn captures_of_the_same_cell_merge() {
    assert_eq!(merge_cells(&ue_cell(500, 632_628), &gnb_cell(500, 1)), Ok(()));
}

#[test]
fn captures_of_different_cells_are_not_merged() {
    for (ue_header, gnb_header, mismatch) in [
        (ue_cell(200, 632_628), gnb_cell(500, 1), "PCI"),
        (ue_cell(500, 623_028), gnb_cell(500, 1), "ARFCN"),
    ] {
        let err = merge_cells(&ue_header, &gnb_header).expect_err("different cells");
        assert!(matches!(err, MergeError::DifferentCells { .. }), "{err:?}");
        assert!(err.to_string().contains(mismatch), "{err}");
    }
}

#[test]
fn numerologies_other_than_0_and_1_are_not_merged() {
    let err = merge_cells("", &gnb_cell(500, 2)).expect_err("numerology 2");
    assert!(err.to_string().contains("numerology"), "{err}");
}

#[test]
fn two_pucchs_in_one_slot_that_differ_by_cyclic_shift_each_find_their_counterpart() {
    let gnb = "\
10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1
10:34:51.315 [PHY] UL 019f 01 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=5 occ=0 sr=1
";
    let ue = "\
10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=5 occ=0 sr=1
10:34:51.314 [PHY] UL 0001 00 479f  204.19 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1
";
    assert_eq!(
        prefixes(ue, gnb),
        vec!["GNB line=2 ue_line=2 hfn=0", "GNB line=3 ue_line=1 hfn=0"]
    );
}

#[test]
fn captures_with_different_numerologies_are_not_merged() {
    let ue = ue_cell(500, 632_628).replace("\"dl_mu\":1", "\"dl_mu\":0");
    let err = merge_cells(&ue, &gnb_cell(500, 1)).expect_err("different numerologies");
    assert!(
        err.to_string()
            .contains("numerology 0 in the UE capture, 1 in the gNB capture"),
        "{err}"
    );
}

#[test]
fn a_gnb_capture_without_a_cell_header_is_not_merged() {
    let err = merge_cells(&ue_cell(500, 632_628), "").expect_err("no gNB cell");
    assert!(matches!(err, MergeError::MissingCell { .. }), "{err:?}");
    assert!(err.to_string().contains("gNB capture"), "{err}");
    // Every value is required: here the numerology is missing.
    let err = merge_cells("", "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD rat=nr\n").expect_err("no numerology");
    assert!(err.to_string().contains("numerology"), "{err}");
}

#[test]
fn a_ue_capture_without_a_cell_header_is_merged() {
    assert_eq!(merge_cells("", &gnb_cell(500, 1)), Ok(()));
}

/// An NGAP block carrying a NAS PDU: `hex` adds a wire dump, `indent` sets the
/// body indentation (Nodes indent differently)
fn ngap(time: &str, header: &str, nas: &str, hex: Option<&str>, indent: usize) -> String {
    let pad = " ".repeat(indent);
    // Real dumps pad the hex part to 49 columns before the ASCII column.
    let dump = hex.map_or(String::new(), |hex| format!("{pad}0000:  {hex:<49}  ..@A\n"));
    format!(
        "{time} [NGAP] {header}\n{dump}{pad}initiatingMessage: {{\n{pad}  procedureCode id-UplinkNASTransport,\n{pad}  value '{nas}'H\n{pad}}}\n"
    )
}

/// gNB-side and core-side copies of one Uplink NAS transport, logged at these times
fn uplink_nas(gnb_time: &str, core_time: &str, nas: &str) -> (String, String) {
    (
        ngap(
            gnb_time,
            "TO 01de 01a0 127.0.1.100:38412 Uplink NAS transport",
            nas,
            Some("00 2e 40 41"),
            8,
        ),
        ngap(core_time, "FROM 01de 01a0 127.0.1.1:38321 Uplink NAS transport", nas, None, 4),
    )
}

/// Merge gNB and core Captures made of these PDU pairs, with `options`
fn merge_ngap(pairs: &[(String, String)], options: &MergeOptions) -> Result<tramex_merge::MergeOutput, MergeError> {
    let gnb: String = pairs.iter().map(|(gnb, _)| gnb.as_str()).collect();
    let core: String = pairs.iter().map(|(_, core)| core.as_str()).collect();
    merge(
        Some(capture("ue.log", "")),
        gnb_capture(&gnb),
        Some(capture("mme.log", &core)),
        options,
    )
}

/// Prefix of each row of a merged log
fn row_prefixes(text: &str) -> Vec<&str> {
    body(text)
        .iter()
        .filter(|line| !line.starts_with(' '))
        .map(|row| row.split(" | ").next().unwrap_or_default())
        .collect()
}

/// Three Uplink NAS transports, the core logging each 1 ms later
fn three_uplinks() -> Vec<(String, String)> {
    vec![
        uplink_nas("10:00:00.000", "10:00:00.001", "7E01"),
        uplink_nas("10:00:00.100", "10:00:00.101", "7E02"),
        uplink_nas("10:00:00.200", "10:00:00.201", "7E03"),
    ]
}

#[test]
fn ngap_pdus_seen_by_gnb_and_core_become_merged_rows() {
    // The NAS values differ although the message names repeat: each finds its own copy.
    let out = merge_ngap(&three_uplinks(), &MergeOptions::default()).expect("merge succeeds");
    assert_eq!(
        row_prefixes(&out.text),
        vec!["GNB line=2 mme_line=1", "GNB line=8 mme_line=6", "GNB line=14 mme_line=11"]
    );
    assert_eq!(out.report.ngap_anchors, 3);
    assert_eq!(out.report.mme_offset_ms, -1);
    assert_eq!(out.report.mme_offset, OffsetProvenance::Estimated { supporting_rows: 3 });
}

#[test]
fn complete_wire_bytes_that_disagree_are_not_a_pair() {
    let mut pairs = three_uplinks();
    // Same decoded body, but the core's wire dump disagrees with the gNB's.
    pairs[1].1 = pairs[1].1.replace(
        "    initiatingMessage",
        &format!("    0000:  {:<49}  ..@B\n    initiatingMessage", "00 2e 40 42"),
    );
    let out = merge_ngap(&pairs, &ALIGNED).expect("merge succeeds");
    assert_eq!(out.report.ngap_anchors, 2);
    assert!(
        row_prefixes(&out.text).contains(&"MME line=6"),
        "{:?}",
        row_prefixes(&out.text)
    );
}

#[test]
fn a_truncated_body_is_not_a_pair() {
    let mut pairs = three_uplinks();
    pairs[1].1 = pairs[1].1.replace("      value '7E02'H\n", "      value '7E02'H\n    ...\n");
    let out = merge_ngap(&pairs, &ALIGNED).expect("merge succeeds");
    assert_eq!(out.report.ngap_anchors, 2);
    assert!(
        row_prefixes(&out.text).contains(&"GNB line=8"),
        "{:?}",
        row_prefixes(&out.text)
    );
}

#[test]
fn pdus_logged_in_the_same_direction_by_both_nodes_are_not_a_pair() {
    let mut pairs = three_uplinks();
    pairs[1].1 = pairs[1].1.replace("FROM 01de", "TO 01de");
    let out = merge_ngap(&pairs, &ALIGNED).expect("merge succeeds");
    assert_eq!(out.report.ngap_anchors, 2);
    assert!(
        row_prefixes(&out.text).contains(&"GNB line=8"),
        "{:?}",
        row_prefixes(&out.text)
    );
}

#[test]
fn core_only_rows_are_kept_and_placed_between_ngap_anchors() {
    let pairs = three_uplinks();
    let gnb: String = pairs.iter().map(|(gnb, _)| gnb.as_str()).collect();
    // The core logged an IMS row between its second and third PDU.
    let core = format!(
        "{}{}10:00:00.150 [IMS] FROM 1a  SIP REGISTER\n{}",
        pairs[0].1, pairs[1].1, pairs[2].1
    );
    let out = merge(
        Some(capture("ue.log", "")),
        gnb_capture(&gnb),
        Some(capture("mme.log", &core)),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(
        row_prefixes(&out.text),
        vec![
            "GNB line=2 mme_line=1",
            "GNB line=8 mme_line=6",
            "MME line=11",
            "GNB line=14 mme_line=12"
        ]
    );
}

#[test]
fn a_manual_core_offset_replaces_the_estimate() {
    let options = MergeOptions {
        ue_offset_ms: None,
        mme_offset_ms: Some(-2),
    };
    let out = merge_ngap(&three_uplinks(), &options).expect("merge succeeds");
    assert_eq!(out.report.mme_offset_ms, -2);
    assert_eq!(out.report.mme_offset, OffsetProvenance::Manual);
    assert_eq!(
        row_prefixes(&out.text),
        vec!["GNB line=2 mme_line=1", "GNB line=8 mme_line=6", "GNB line=14 mme_line=11"]
    );
}

#[test]
fn without_a_core_estimate_or_offset_the_merge_stops() {
    let err = merge_ngap(&three_uplinks()[..2], &MergeOptions::default()).expect_err("two pairs are not enough");
    assert!(matches!(err, MergeError::NoClockOffset { .. }), "{err:?}");
    assert!(err.to_string().contains("gNB↔MME"), "{err}");
    assert!(err.to_string().contains("--mme-offset-ms"), "{err}");
}

#[test]
fn a_hex_dump_whose_text_column_ends_in_dots_is_not_a_truncation() {
    let mut pairs = three_uplinks();
    // Real dump line: bytes 0x20 0x01 0xdf 0x00 print as " ...".
    pairs[1].0 = pairs[1].0.replace("  ..@A\n", "  .,@......... ...\n");
    let out = merge_ngap(&pairs, &ALIGNED).expect("merge succeeds");
    assert_eq!(out.report.ngap_anchors, 3);
}

#[test]
fn repeated_ngap_names_close_in_time_pair_by_payload() {
    // Two Uplink NAS transports 5 ms apart: only the payload tells them apart.
    let pairs = [
        uplink_nas("10:00:00.000", "10:00:00.001", "7E01"),
        uplink_nas("10:00:00.005", "10:00:00.006", "7E02"),
        uplink_nas("10:00:00.200", "10:00:00.201", "7E03"),
    ];
    let gnb: String = pairs.iter().map(|(gnb, _)| gnb.as_str()).collect();
    // The core logged the first two the other way round.
    let core = format!("{}{}{}", pairs[1].1, pairs[0].1, pairs[2].1);
    let out = merge(
        Some(capture("ue.log", "")),
        gnb_capture(&gnb),
        Some(capture("mme.log", &core)),
        &ALIGNED,
    )
    .expect("merge succeeds");
    assert_eq!(
        row_prefixes(&out.text),
        vec!["GNB line=2 mme_line=6", "GNB line=8 mme_line=1", "GNB line=14 mme_line=11"]
    );
}

#[test]
fn equal_wire_bytes_pair_whatever_the_decoded_text() {
    let mut pairs = three_uplinks();
    // Both Nodes logged the same bytes; the core decoded them differently.
    pairs[1].1 = pairs[1].1.replace(
        "    initiatingMessage",
        &format!("    0000:  {:<49}  ..@A\n    initiatingMessage", "00 2e 40 41"),
    );
    pairs[1].1 = pairs[1].1.replace("procedureCode id-UplinkNASTransport", "procedureCode 46");
    let out = merge_ngap(&pairs, &ALIGNED).expect("merge succeeds");
    assert!(
        row_prefixes(&out.text).contains(&"GNB line=8 mme_line=6"),
        "{:?}",
        row_prefixes(&out.text)
    );
}

#[test]
fn a_gnb_capture_alone_is_a_merged_log_of_its_rows() {
    let gnb = gnb_capture("10:00:00.000 [RRC] UL 0001 01 DCCH-NR: UL information transfer\n");
    let out = merge(None, gnb, None, &MergeOptions::default()).expect("merge succeeds");
    assert_eq!(row_prefixes(&out.text), vec!["GNB line=2"]);
    assert!(
        out.text
            .contains(r#"# Tramex-Inputs: {"gnb":"gnb.log","mme":null,"mme_offset_ms":null,"ue":null,"ue_offset_ms":null}"#),
        "{}",
        out.text
    );
    assert_eq!(out.report.ue_offset, OffsetProvenance::NoCapture);
    assert_eq!(out.report.mme_offset, OffsetProvenance::NoCapture);
    assert!(
        out.report
            .to_string()
            .contains("offsets: ue=- (no capture), mme=- (no capture)"),
        "{}",
        out.report
    );
}

#[test]
fn without_a_core_capture_the_ue_rows_still_merge() {
    let pairs = three_uplinks();
    let gnb: String = pairs.iter().map(|(gnb, _)| gnb.as_str()).collect();
    let ue = "10:00:00.050 [NAS] UL 0001 5GMM: Registration request\n";
    let out = merge(Some(capture("ue.log", ue)), gnb_capture(&gnb), None, &ALIGNED).expect("merge succeeds");
    assert_eq!(out.report.mme_offset, OffsetProvenance::NoCapture);
    assert!(
        row_prefixes(&out.text).contains(&"UE line=1"),
        "{:?}",
        row_prefixes(&out.text)
    );
    assert!(!out.text.contains("mme_line="));
}
