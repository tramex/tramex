//! HARQ feedback links (PDSCH → the PUCCH/PUSCH carrying its ACK) and the
//! incremental association of traces loaded in batches.
use std::path::{Path, PathBuf};
use tramex_tools::data::{Data, Trace};
use tramex_tools::interface::association::{AssociationRules, AssociationStatus, Associator};
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::types::SourceLog;

fn fixture(name: &str) -> String {
    let dir = if std::env::current_dir().unwrap().ends_with("tramex-tools") {
        PathBuf::from("tests")
    } else {
        Path::new(file!()).parent().unwrap().to_path_buf()
    };
    std::fs::read_to_string(dir.join(name)).unwrap()
}

/// Every trace of `content`, before any association
fn load(content: &str) -> Data {
    let mut file = File::new_file_content(PathBuf::from("capture.log"), content.to_string());
    let mut data = Data::default();
    while !file.full_read {
        file.get_more_data(Layers::all_debug(), &mut data).expect("log loads");
    }
    data
}

fn associated(content: &str, perspective: SourceLog) -> Data {
    let mut data = load(content);
    let mut rules = AssociationRules::new();
    rules.set_perspective(perspective);
    data.compute_all_associations(&rules);
    data
}

/// Index of the trace whose header contains `substr`
fn idx(data: &Data, substr: &str) -> usize {
    data.events
        .iter()
        .position(|t| t.text.as_ref().and_then(|v| v.first()).is_some_and(|l| l.contains(substr)))
        .unwrap_or_else(|| panic!("no trace with '{substr}'"))
}

fn found(status: &AssociationStatus) -> Vec<usize> {
    let mut indices = status.get_indices().cloned().unwrap_or_default();
    indices.sort_unstable();
    indices
}

#[test]
fn a_pdsch_is_linked_to_the_uplink_row_carrying_its_ack() {
    let data = associated(&fixture("gnb_feedback.log"), SourceLog::ENB);
    for (pdsch, feedback) in [
        ("981.10 PDSCH", "981.18 PUCCH"),
        ("983.6 PDSCH", "983.18 PUCCH"),
        ("987.7 PDSCH", "987.18 PUSCH"),
    ] {
        let (pdsch, feedback) = (idx(&data, pdsch), idx(&data, feedback));
        assert_eq!(found(&data.events[pdsch].relation.feedback_at), vec![feedback]);
        assert_eq!(found(&data.events[feedback].relation.feedback_for), vec![pdsch]);
    }
}

#[test]
fn one_ack_row_can_answer_several_pdsch() {
    let data = associated(&fixture("ue_feedback.log"), SourceLog::UE);
    let pucch = idx(&data, "181.18 PUCCH");
    let pdschs = vec![idx(&data, "181.6 PDSCH"), idx(&data, "181.10 PDSCH")];
    assert_eq!(found(&data.events[pucch].relation.feedback_for), pdschs);
    for pdsch in pdschs {
        assert_eq!(found(&data.events[pdsch].relation.feedback_at), vec![pucch]);
    }
}

/// Without a `dl_mu`, a frame has 20 slots; the occasion wraps over frames and SFN cycles
#[test]
fn the_feedback_slot_wraps_over_frames_and_sfn_cycles() {
    let data = associated(
        "10:00:00.000 [PHY] DL 0001 00 4601  10.19 PDSCH: harq=0 prb=0:2 symb=1:13 k1=2 CW0: tb_len=32 mod=2 rv_idx=0\n\
         10:00:00.001 [PHY] UL 0001 00 4601  11.1 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         10:00:00.002 [PHY] DL 0001 00 4601  1023.18 PDSCH: harq=1 prb=0:2 symb=1:13 k1=4 CW0: tb_len=32 mod=2 rv_idx=0\n\
         10:00:00.003 [PHY] UL 0001 00 4601  0.2 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n",
        SourceLog::ENB,
    );
    assert_eq!(found(&data.events[0].relation.feedback_at), vec![1]);
    assert_eq!(found(&data.events[2].relation.feedback_at), vec![3]);
}

#[test]
fn feedback_must_match_the_ue_the_cell_and_the_rnti() {
    let data = associated(
        "10:00:00.000 [PHY] DL 0001 00 4601  10.10 PDSCH: harq=0 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0\n\
         10:00:00.001 [PHY] UL 0002 00 4601  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         10:00:00.001 [PHY] UL 0001 01 4601  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         10:00:00.001 [PHY] UL 0001 00 4602  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         10:00:00.001 [PHY] UL 0001 00 4601  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 sr=1\n\
         10:00:00.100 [PHY] UL 0001 00 4601  20.0 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 sr=1\n",
        SourceLog::ENB,
    );
    assert_eq!(data.events[0].relation.feedback_at, AssociationStatus::NotFound);
    for row in 1..=4 {
        assert!(!data.events[row].relation.feedback_for.is_found(), "row {row}");
    }
}

#[test]
fn two_ack_rows_on_the_same_occasion_link_nothing() {
    let data = associated(
        "10:00:00.000 [PHY] DL 0001 00 4601  10.10 PDSCH: harq=0 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0\n\
         10:00:00.001 [PHY] UL 0001 00 4601  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         10:00:00.001 [PHY] UL 0001 00 4601  10.18 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK ack=1\n",
        SourceLog::ENB,
    );
    assert_eq!(data.events[0].relation.feedback_at, AssociationStatus::NotFound);
    assert!(!data.events[1].relation.feedback_for.is_found());
    assert!(!data.events[2].relation.feedback_for.is_found());
}

#[test]
fn a_pdsch_without_k1_has_no_feedback() {
    let data = associated(
        "10:00:00.000 [PHY] DL 0001 00 4601  10.10 PDSCH: harq=0 prb=0:2 symb=1:13 CW0: tb_len=32 mod=2 rv_idx=0\n\
         10:00:00.001 [PHY] UL 0001 00 4601  10.10 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n",
        SourceLog::ENB,
    );
    assert_eq!(data.events[0].relation.feedback_at, AssociationStatus::NotApplicable);
}

/// In a merged log, a PDSCH of one Node is never answered by a row of the other Node
#[test]
fn feedback_links_stay_within_a_node() {
    let data = associated(
        "# TRAMEX-MERGED 1\n\
         UE line=1 hfn=0 | 10:00:00.000 [PHY] DL 0001 00 4601  10.10 PDSCH: harq=0 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0\n\
         GNB line=1 hfn=0 | 10:00:00.000 [PHY] DL 0001 00 4601  10.10 PDSCH: harq=0 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0\n\
         GNB line=2 hfn=0 | 10:00:00.001 [PHY] UL 0001 00 4601  10.18 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 ack=1\n\
         GNB line=3 hfn=0 | 10:00:00.100 [PHY] UL 0001 00 4601  20.0 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 sr=1\n\
         UE line=2 hfn=0 | 10:00:00.100 [PHY] UL 0001 00 4601  20.0 PUCCH: format=1 prb=1 symb=0:14 cs=2 occ=0 sr=1\n",
        SourceLog::ENB,
    );
    assert_eq!(data.events[0].relation.feedback_at, AssociationStatus::NotFound);
    assert_eq!(found(&data.events[1].relation.feedback_at), vec![2]);
    assert_eq!(found(&data.events[2].relation.feedback_for), vec![1]);
}

fn snapshot(events: &[Trace]) -> Vec<[Vec<usize>; 4]> {
    events
        .iter()
        .map(|t| {
            let r = &t.relation;
            [
                found(&r.parent),
                found(&r.child),
                found(&r.feedback_at),
                found(&r.feedback_for),
            ]
        })
        .collect()
}

/// Loading in batches gives the same links as loading at once, and every link that
/// lands on a trace of an earlier batch is reported
#[test]
fn batches_give_the_links_of_a_single_load() {
    for (fixture_name, perspective) in [("gnb_feedback.log", SourceLog::ENB), ("ue_feedback.log", SourceLog::UE)] {
        let content = fixture(fixture_name);
        let whole = associated(&content, perspective);
        let mut rules = AssociationRules::new();
        rules.set_perspective(perspective);

        for batch in [1, 3, 7] {
            let all = load(&content);
            let mut loaded: Vec<Trace> = Vec::new();
            let mut associator = Associator::new();
            let mut reported = Vec::new();
            for chunk in all.events.chunks(batch) {
                let from = loaded.len();
                loaded.extend_from_slice(chunk);
                let updated = associator.advance(&mut loaded, &rules, from, all.metadata.dl_mu);
                assert!(
                    updated.iter().all(|i| *i < from),
                    "{fixture_name}/{batch}: only earlier traces are reported"
                );
                reported.extend(updated);
            }
            reported.extend(associator.finish(&mut loaded));
            assert_eq!(
                snapshot(&loaded),
                snapshot(&whole.events),
                "{fixture_name} in batches of {batch}"
            );
            assert!(
                loaded.iter().all(|t| !matches!(t.relation.parent, AssociationStatus::Pending)
                    && !matches!(t.relation.feedback_at, AssociationStatus::Pending)),
                "{fixture_name}/{batch}: nothing left pending"
            );
            if batch == 1 {
                // every PDSCH gets its feedback after its own batch
                let pdsch = idx(&whole, "PDSCH");
                assert!(
                    reported.contains(&pdsch),
                    "{fixture_name}: late feedback of {pdsch} is reported"
                );
            }
        }
    }
}

/// While its feedback window is not loaded yet, a PDSCH waits
#[test]
fn a_pdsch_waits_for_its_feedback_window() {
    let all = load(&fixture("gnb_feedback.log"));
    let pdsch = idx(&all, "981.10 PDSCH");
    let mut loaded = all.events[..=pdsch].to_vec();
    let mut associator = Associator::new();
    associator.advance(&mut loaded, &AssociationRules::new(), 0, all.metadata.dl_mu);
    assert_eq!(loaded[pdsch].relation.feedback_at, AssociationStatus::Pending);
    associator.finish(&mut loaded);
    assert_eq!(loaded[pdsch].relation.feedback_at, AssociationStatus::NotFound);
}
