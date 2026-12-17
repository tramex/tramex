//! Scheduling links: PDCCH → the PDSCH/PUSCH it schedules.
use std::path::{Path, PathBuf};
use tramex_tools::data::Data;
use tramex_tools::interface::association::{AssociationRules, AssociationStatus, Associator, TraceRelation};
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::parse_config::Technology;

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

fn associated(content: &str) -> Data {
    let mut data = load(content);
    data.compute_all_associations(&AssociationRules::new());
    data
}

/// Index of the trace whose header contains `substr`
fn idx(data: &Data, substr: &str) -> usize {
    data.events
        .iter()
        .position(|t| t.text.as_ref().and_then(|v| v.first()).is_some_and(|l| l.contains(substr)))
        .unwrap_or_else(|| panic!("no trace with '{substr}'"))
}

/// Rows the PDCCH at `row` schedules
fn schedules(data: &Data, row: usize) -> Vec<usize> {
    data.events[row].relation.schedules.get_indices().cloned().unwrap_or_default()
}

/// PDCCHs scheduling the data at `row`
fn scheduled_by(data: &Data, row: usize) -> Vec<usize> {
    data.events[row]
        .relation
        .scheduled_by
        .get_indices()
        .cloned()
        .unwrap_or_default()
}

/// A PDCCH row, with its DCI fields on their own lines
fn pdcch(header: &str, fields: &[&str]) -> String {
    let fields: String = fields.iter().map(|field| format!("\t\t{field}\n")).collect();
    format!("10:00:00.000 [PHY] DL {header}\n{fields}")
}

/// A DL grant for process `harq` at slot 10.10, on time allocation 1
fn dl_grant(harq: u8, rv_idx: u8) -> String {
    pdcch(
        "0001 01 4601  10.10 PDCCH: ss_id=2 cce_index=4 al=2 dci=1_1",
        &[
            "time_domain_rsc=1",
            "ndi1=0",
            &format!("rv_idx1={rv_idx}"),
            &format!("harq_process={harq}"),
        ],
    )
}

/// A PDSCH of process 3 at `slot`
fn pdsch(slot: &str) -> String {
    format!(
        "10:00:00.001 [PHY] DL 0001 01 4601  {slot} PDSCH: harq=3 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0 retx=0\n"
    )
}

#[test]
fn a_pdcch_is_linked_to_the_data_it_schedules() {
    let data = associated(&fixture("gnb_feedback.log"));
    for (grant, scheduled) in [
        ("981.10 PDCCH", "981.10 PDSCH"), // DCI 1_1: same slot
        ("982.15 PDCCH", "982.19 PUSCH"), // DCI 0_1: k2=4
        ("983.6 PDCCH", "983.6 PDSCH"),   // DCI 1_1
        ("987.11 PDCCH", "987.18 PUSCH"), // DCI 0_1: k2=7
    ] {
        let (grant, scheduled) = (idx(&data, grant), idx(&data, scheduled));
        assert_eq!(schedules(&data, grant), [scheduled]);
        assert_eq!(scheduled_by(&data, scheduled), [grant]);
    }
    // Its PDCCH is not in the excerpt
    let alone = idx(&data, "987.7 PDSCH");
    assert_eq!(data.events[alone].relation.scheduled_by, AssociationStatus::NotFound);
}

#[test]
fn the_pusch_slot_wraps_over_the_sfn_cycle() {
    let data = associated(&format!(
        "{}10:00:00.005 [PHY] UL 0001 01 4601  0.2 PUSCH: harq=0 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK\n",
        pdcch(
            "0001 01 4601  1023.18 PDCCH: ss_id=2 cce_index=4 al=2 dci=0_1 k2=4",
            &["harq_process=0", "ndi=1", "rv_idx=0"]
        )
    ));
    assert_eq!(schedules(&data, 0), [1]);
}

#[test]
fn the_data_can_be_logged_before_its_pdcch() {
    let data = associated(&format!("{}{}", pdsch("10.10"), dl_grant(3, 0)));
    assert_eq!(schedules(&data, 1), [0]);
}

#[test]
fn harq_and_rv_must_agree_when_both_are_logged() {
    for grant in [dl_grant(4, 0), dl_grant(3, 2)] {
        let data = associated(&format!("{grant}{}", pdsch("10.10")));
        assert_eq!(data.events[0].relation.schedules, AssociationStatus::NotFound);
        assert_eq!(data.events[1].relation.scheduled_by, AssociationStatus::NotFound);
    }
    // A SIB has no HARQ process: nothing disagrees
    let data = associated(&format!(
        "{}10:00:00.000 [PHY] DL    - 01 ffff  10.0 PDSCH: harq=si prb=3:7 symb=2:12 CW0: tb_len=84 mod=2 rv_idx=0 cr=0.44\n",
        pdcch(
            "   - 01 ffff  10.0 PDCCH: ss_id=0 cce_index=0 al=4 dci=1_0",
            &["time_domain_rsc=0", "rv_idx=0", "si_indicator=0"]
        )
    ));
    assert_eq!(schedules(&data, 0), [1]);
}

#[test]
fn the_cell_the_rnti_and_the_channel_must_match() {
    let data = associated(&format!(
        "{}{}{}10:00:00.001 [PHY] UL 0001 01 4601  10.10 PUSCH: harq=3 prb=3 symb=0:14 CW0: tb_len=141 mod=8 rv_idx=0 crc=OK\n",
        dl_grant(3, 0),
        pdsch("10.10").replace(" 4601 ", " 4602 "),
        pdsch("10.10").replace(" 01 4601 ", " 02 4601 "),
    ));
    assert_eq!(data.events.len(), 4);
    assert_eq!(data.events[0].relation.schedules, AssociationStatus::NotFound);
}

#[test]
fn two_candidates_link_nothing() {
    for rows in [
        [dl_grant(3, 0), pdsch("10.10"), pdsch("10.10")],
        [dl_grant(3, 0), dl_grant(3, 0), pdsch("10.10")],
    ] {
        let data = associated(&rows.concat());
        for trace in &data.events {
            assert!(!trace.relation.schedules.is_found());
            assert!(!trace.relation.scheduled_by.is_found());
        }
    }
}

/// The same slot number one SFN cycle later is another slot
#[test]
fn the_data_must_be_logged_close_to_the_pdcch() {
    let late = pdsch("10.10").replace("10:00:00.001", "10:00:10.240");
    let data = associated(&format!("{}{late}", dl_grant(3, 0)));
    assert_eq!(data.events[0].relation.schedules, AssociationStatus::NotFound);
}

#[test]
fn links_do_not_apply_to_lte() {
    let mut data = load(
        "10:00:00.000 [PHY] DL 0001 01 4601  10.1 PDCCH: ss_id=2 cce_index=0/4 L=4 dci=1A\n\
         10:00:00.000 [PHY] DL 0001 01 4601  10.1 PDSCH: harq=3 prb=0:2 symb=1:13 CW0: tb_len=32 mod=2 rv_idx=0 retx=0\n",
    );
    data.metadata.technology = Technology::LTE;
    data.compute_all_associations(&AssociationRules::new());
    assert_eq!(data.events[0].relation.schedules, AssociationStatus::NotApplicable);
    assert_eq!(data.events[1].relation.scheduled_by, AssociationStatus::NotApplicable);
}

/// In a merged log, links stay within a Node, and a Merged row belongs to both. Each
/// Node numbers its cells on its own: the Merged row has the gNB's cell.
#[test]
fn links_stay_within_a_node_and_a_merged_row_belongs_to_both() {
    let pdcch = "PDCCH: ss_id=2 cce_index=4 al=2 dci=1_1";
    let pdsch = "PDSCH: harq=3 prb=0:2 symb=1:13 k1=8 CW0: tb_len=32 mod=2 rv_idx=0";
    let data = associated(&format!(
        "# TRAMEX-MERGED 1\n\
         UE line=1 hfn=0 | 10:00:00.000 [PHY] DL 0001 00 4601  10.10 {pdcch}\n\
         GNB line=1 hfn=0 | 10:00:00.000 [PHY] DL 0002 01 4601  10.10 {pdsch}\n\
         GNB line=2 hfn=0 | 10:00:00.005 [PHY] DL 0002 01 4601  11.10 {pdcch}\n\
         UE line=3 hfn=0 | 10:00:00.005 [PHY] DL 0001 00 4601  11.10 {pdcch}\n\
         GNB line=4 ue_line=5 hfn=0 | 10:00:00.005 [PHY] DL 0002 01 4601  11.10 {pdsch}\n"
    ));
    assert_eq!(data.events[0].relation.schedules, AssociationStatus::NotFound);
    assert_eq!(data.events[1].relation.scheduled_by, AssociationStatus::NotFound);
    assert_eq!(scheduled_by(&data, 4), [2, 3]);
    assert_eq!((schedules(&data, 2), schedules(&data, 3)), (vec![4], vec![4]));
}

/// An RRC row of UE 1 carrying `asn1`
fn rrc(message: &str, asn1: &str) -> String {
    format!("10:00:00.000 [RRC] DL 0001 01 {message}\n        {{\n          {asn1}\n        }}\n")
}

/// The entries of a time allocation list, with `k0` on entry 1
fn entries(k0: u8) -> String {
    format!(
        "{{ {{ mappingType typeA, startSymbolAndLength 40 }}, \
         {{ k0 {k0}, mappingType typeA, startSymbolAndLength 57 }} }}"
    )
}

const SETUP: &str = "DCCH-NR: RRC setup";
const RECONFIGURATION: &str = "DCCH-NR: RRC reconfiguration";

/// An RRC message giving its own list to the UE
fn dedicated(message: &str, k0: u8) -> String {
    let list = entries(k0);
    rrc(
        message,
        &format!("pdsch-Config setup: {{ pdsch-TimeDomainAllocationList setup: {list} }}"),
    )
}

#[test]
fn k0_comes_from_the_list_of_the_ue_then_from_sib1() {
    let list = entries(1);
    let sib1 = rrc(
        "BCCH-NR: SIB1",
        &format!("pdsch-ConfigCommon setup: {{ pdsch-TimeDomainAllocationList {list} }}"),
    );
    let connected = sib1.clone() + &dedicated(SETUP, 2);
    let unrelated = rrc(RECONFIGURATION, "pdsch-Config setup: { mcs-Table qam256 }");
    let release = rrc(
        RECONFIGURATION,
        "pdsch-Config setup: { pdsch-TimeDomainAllocationList release: NULL }",
    );
    let new_connection = rrc(SETUP, "radioBearerConfig { drb 1 }");
    for (configuration, slot) in [
        (String::new(), "10.10"),
        (sib1, "10.11"),
        (connected.clone(), "10.12"),
        (connected.clone() + &dedicated(RECONFIGURATION, 3), "10.13"),
        (connected.clone() + &unrelated, "10.12"),
        (connected.clone() + &release, "10.11"),
        (connected + &new_connection, "10.11"),
    ] {
        let data = associated(&format!("{configuration}{}{}", dl_grant(3, 0), pdsch(slot)));
        let last = data.events.len() - 1;
        assert_eq!(schedules(&data, last - 1), [last], "{slot} after {configuration}");
    }
}

/// Loading in batches gives the same links as loading at once
#[test]
fn batches_give_the_links_of_a_single_load() {
    let links = |relation: &TraceRelation| (relation.schedules.clone(), relation.scheduled_by.clone());
    for name in ["gnb_feedback.log", "ue_feedback.log"] {
        let content = fixture(name);
        let whole = associated(&content);
        for batch in [1, 3, 7] {
            let all = load(&content);
            let mut loaded = Vec::new();
            let mut associator = Associator::new();
            for chunk in all.events.chunks(batch) {
                let from = loaded.len();
                loaded.extend_from_slice(chunk);
                associator.advance(&mut loaded, &AssociationRules::new(), from, &all.metadata);
            }
            associator.finish(&mut loaded);
            for (row, (one, other)) in loaded.iter().zip(&whole.events).enumerate() {
                assert_eq!(links(&one.relation), links(&other.relation), "{name}/{batch} row {row}");
            }
        }
    }
}
