use tramex_merge::{CaptureInput, MergeOptions, merge};

fn capture<'a>(name: &'a str, text: &'a str) -> CaptureInput<'a> {
    CaptureInput { name, text }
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
        capture("ue.log", ue),
        capture("gnb.log", gnb),
        capture("mme.log", mme),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");

    assert_eq!(out.text.lines().next(), Some("# TRAMEX-MERGED 1"));
    assert_eq!(
        body(&out.text),
        vec![
            "MME line=2 | 10:00:00.000 [NAS] FROM 1a  Registration request",
            "GNB line=2 | 10:00:00.010 [RRC] UL 0001 01 019f  PUCCH: hello",
            "UE line=2 | 10:00:00.020 [RRC] UL 0001 00 019f  CCCH: hi",
            "\tcontinuation line",
            "GNB line=3 | 10:00:00.030 [MAC] DL 0001 01 019f  something",
            "UE line=4 | 10:00:00.040 [MAC] DL 0001 00 019f  other",
        ]
    );
    assert_eq!((out.report.gnb_rows, out.report.ue_rows, out.report.mme_rows), (2, 2, 1));
}

fn merge_texts(ue: &str, gnb: &str, mme: &str, options: MergeOptions) -> Vec<String> {
    let out = merge(
        capture("ue.log", ue),
        capture("gnb.log", gnb),
        capture("mme.log", mme),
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
        merge_texts(ue, gnb, "", MergeOptions::default()),
        vec![
            "UE line=1 hfn=0 | 10:00:00.015 [PHY] DL 0001 00 4601   10.0 PDSCH: c",
            "GNB line=1 hfn=0 | 10:00:00.020 [PHY] DL 0001 01 019f   10.0 PDSCH: a",
            "GNB line=2 hfn=0 | 10:00:00.010 [PHY] UL 0001 01 019f    9.12 PUSCH: b",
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
        merge_texts(ue, gnb, "", MergeOptions::default()),
        vec![
            "GNB line=1 | 10:00:00.012 [MAC] DL 0001 01 019f  g",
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
        merge_texts(ue, gnb, "", MergeOptions::default()),
        vec![
            "GNB line=1 | 23:59:59.990 [MAC] DL 0001 01 019f  before",
            "UE line=1 | 23:59:59.995 [MAC] DL 0001 00 019f  ue before",
            "UE line=2 | 00:00:00.005 [MAC] DL 0001 00 019f  ue after",
            "GNB line=2 | 00:00:00.010 [MAC] DL 0001 01 019f  after",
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
        ue_offset_ms: 20,
        mme_offset_ms: -45,
    };
    assert_eq!(
        merge_texts(ue, gnb, mme, options),
        vec![
            "MME line=1 | 10:00:00.050 [NAS] FROM 1a  m",
            "GNB line=1 | 10:00:00.010 [MAC] DL 0001 01 019f  g1",
            "UE line=1 | 10:00:00.000 [MAC] DL 0001 00 019f  u",
            "GNB line=2 | 10:00:00.030 [MAC] DL 0001 01 019f  g2",
        ]
    );
}

#[test]
fn crlf_input_is_copied_with_lf_line_endings() {
    let gnb = "10:00:00.010 [NGAP] TO 1a 127.0.1.1:38412 Downlink NAS transport | odd\r\n  {\r\n\t  value 1 | 2\r\n  }\r\n";
    assert_eq!(
        merge_texts("", gnb, "", MergeOptions::default()),
        vec![
            "GNB line=1 | 10:00:00.010 [NGAP] TO 1a 127.0.1.1:38412 Downlink NAS transport | odd",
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
        capture("C:/captures/ue-export.log", ""),
        capture("/home/me/enb-export.log", gnb),
        capture("mme-export.log", ""),
        &MergeOptions {
            ue_offset_ms: -1,
            mme_offset_ms: 0,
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
            capture("ue.log", ""),
            capture("gnb.log", gnb),
            capture("mme.log", ""),
            &MergeOptions::default(),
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
        merge_texts(ue, "", "", MergeOptions::default()),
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
        merge_texts(&ue, &gnb, "", MergeOptions::default()),
        vec![
            format!("GNB line=1 ue_line=1 hfn=0 ue_cr=0.82 ue_crc=OK ue_snr=32.5 ue_epre=-85.7 | {GNB_PDSCH}"),
            "UE line=3 | 10:34:51.346 [MAC] DL 0001 00 479f  LCID:1 len=30".to_string(),
            format!("GNB line=2 ue_line=4 hfn=0 ue_cr=0.86 | {GNB_PUSCH}"),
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
    let rows = merge_texts(&ue, &gnb, "", MergeOptions::default());
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("GNB line=1 ue_line=2 hfn=0 | "), "{}", rows[0]);
    assert!(rows[1].starts_with("GNB line=2 ue_line=1 hfn=0 | "), "{}", rows[1]);
}

#[test]
fn a_signature_seen_twice_on_one_side_is_left_unmerged() {
    let gnb = format!("{}\n", pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"));
    let twice = pdsch("10:00:00.002", "0001 00", "479f", "100.1", "0:2");
    let ue = format!("{twice}\n{twice}\n");
    let out = merge(
        capture("ue.log", &ue),
        capture("gnb.log", &gnb),
        capture("mme.log", ""),
        &MergeOptions::default(),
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
    let rows = merge_texts(&ue, &gnb, "", MergeOptions::default());
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("GNB line=1 hfn=0 | "), "{}", rows[0]);
    assert!(rows[1].starts_with("GNB line=2 ue_line=1 hfn=1 | "), "{}", rows[1]);
}

#[test]
fn rows_further_apart_than_the_window_are_not_anchors() {
    let gnb = format!("{}\n", pdsch("10:00:00.000", "019f 01", "479f", "100.1", "0:2"));
    let ue = format!("{}\n", pdsch("10:00:00.030", "0001 00", "479f", "100.1", "0:2"));
    let rows = merge_texts(&ue, &gnb, "", MergeOptions::default());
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
        capture("ue.log", &ue),
        capture("gnb.log", &gnb),
        capture("mme.log", ""),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    let prefixes: Vec<&str> = body(&out.text)
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default())
        .collect();
    assert_eq!(
        prefixes,
        vec![
            "GNB line=1 ue_line=3 hfn=0",
            "UE line=4",
            "GNB line=2 ue_line=1 hfn=0",
            "UE line=2",
            "GNB line=3",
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
    let prefixes: Vec<String> = merge_texts(&ue, &gnb, mme, MergeOptions::default())
        .iter()
        .map(|row| row.split(" | ").next().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        prefixes,
        vec!["MME line=1", "GNB line=1 ue_line=1 hfn=0", "MME line=2", "GNB line=2"]
    );
}
