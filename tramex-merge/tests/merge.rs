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
    let ue = "10:00:00.015 [PHY] DL 0001 00 019f   10.0 PDSCH: c\n";
    assert_eq!(
        merge_texts(ue, gnb, "", MergeOptions::default()),
        vec![
            "UE line=1 | 10:00:00.015 [PHY] DL 0001 00 019f   10.0 PDSCH: c",
            "GNB line=1 | 10:00:00.020 [PHY] DL 0001 01 019f   10.0 PDSCH: a",
            "GNB line=2 | 10:00:00.010 [PHY] UL 0001 01 019f    9.12 PUSCH: b",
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
            "UE line=1 | 10:00:00.020 [PHY] DL 0001 00 019f   10.0 PDSCH: first",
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
fn blocks_are_copied_unchanged_from_crlf_input() {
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
