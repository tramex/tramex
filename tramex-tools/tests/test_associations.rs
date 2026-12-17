use std::path::Path;
use tramex_tools::data::Data;
use tramex_tools::interface::association::{
    AssociationRules, AssociationStatus, Associator, CaptureOrder, ToPhyRule, TraceMatcher,
};
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::{Layer, Layers};
use tramex_tools::interface::types::SourceLog;

fn get_path(p: &str) -> String {
    if std::env::current_dir().unwrap().ends_with("tramex-tools") {
        return Path::new("tests").join(p).to_string_lossy().to_string();
    }
    let filename = file!();
    Path::new(filename).parent().unwrap().join(p).to_string_lossy().to_string()
}

const NB_EVENTS: usize = 26;
#[test]
fn test_nas_rrc_associations() {
    // Read and parse the log file like other tests
    let filename = &get_path("gnb_assocations.log");
    let content = std::fs::read_to_string(filename).unwrap();
    let mut file = File::new_file_content(filename.into(), content);
    let mut data: Data = Default::default();

    // Load all data from file, capturing any errors
    let mut parse_errors = Vec::new();
    while !file.full_read {
        if let Err(e) = file.get_more_data(Layers::all_debug(), &mut data) {
            parse_errors.extend(e);
        }
    }
    if !parse_errors.is_empty() {
        println!("Parse errors: {:?}", parse_errors.len());
        for e in &parse_errors {
            println!("  - {}", e.message);
        }
    }
    assert!(parse_errors.is_empty(), "Parse errors");

    // Print parsed traces
    println!("\n=== Parsed Traces ===");
    println!("Total traces: {}", data.events.len());
    assert!(
        data.events.len() == NB_EVENTS,
        "Total traces should be {}, found {}",
        NB_EVENTS,
        data.events.len()
    );

    // for (idx, trace) in data.events.iter().enumerate() {
    //     let msg_name = trace.additional_infos.get_message_name().unwrap_or_default();
    //     println!("Trace {}: {:?} - {}", idx, trace.layer, msg_name);
    // }

    // Compute ALL associations automatically
    let rules = AssociationRules::new();
    data.compute_all_associations(&rules);

    // Show relationship status for all traces
    println!("\n=== Relationship Status ===");
    for (idx, trace) in data.events.iter().enumerate() {
        let parent_status = &trace.relation.parent;
        let child_status = &trace.relation.child;
        println!(
            "Trace {} ({:?}): parent={:?}, child={:?}",
            idx, trace.layer, parent_status, child_status
        );
    }

    assert!(
        data.events[0].relation.get_child_indices() == Some(&vec![1]),
        "Child index of trace 0 should be 1"
    );
    assert!(
        data.events[1].relation.get_parent_indices() == Some(&vec![0]),
        "Parent index of trace 1 should be 0"
    );

    assert!(!data.events[2].relation.has_child(), "Trace 2 should have no child");
    assert!(!data.events[13].relation.has_parent(), "Trace 13 should have no parent");

    assert!(
        data.events[14].relation.get_child_indices() == Some(&vec![15]),
        "Child index of trace 14 should be 15"
    );
    assert!(
        data.events[15].relation.get_parent_indices() == Some(&vec![14, 16]),
        "Parent index of trace 15 should be 14 and 16"
    );
    assert!(
        data.events[16].relation.get_child_indices() == Some(&vec![15]),
        "Child index of trace 16 should be 15"
    );

    assert!(
        data.events[17].relation.get_child_indices() == Some(&vec![18]),
        "Child index of trace 17 should be 18"
    );
    assert!(
        data.events[18].relation.get_parent_indices() == Some(&vec![17, 19]),
        "Parent index of trace 18 should be 17 and 19"
    );
    assert!(
        data.events[19].relation.get_child_indices() == Some(&vec![18]),
        "Child index of trace 19 should be 18"
    );
    // RRC reconfiguration with a dedicatedNAS-MessageList carrying two NAS messages
    assert!(
        data.events[20].relation.get_child_indices() == Some(&vec![21, 22]),
        "Child indices of trace 20 should be 21 and 22"
    );
    assert!(
        data.events[21].relation.get_parent_indices() == Some(&vec![20]),
        "Parent index of trace 21 should be 20"
    );
    assert!(
        data.events[22].relation.get_parent_indices() == Some(&vec![20]),
        "Parent index of trace 22 should be 20"
    );

    // RRC setup complete carrying an integrity-protected Registration request (24)
    // whose NAS message container holds the plain Registration request (25)
    assert!(
        data.events[23].relation.get_child_indices() == Some(&vec![24, 25]),
        "Child indices of trace 23 should be 24 and 25"
    );
    assert!(
        data.events[24].relation.get_parent_indices() == Some(&vec![23]),
        "Parent index of trace 24 should be 23"
    );
    assert!(
        data.events[25].relation.get_parent_indices() == Some(&vec![23]),
        "Parent index of trace 25 should be 23"
    );
}

/// Find the index of the first trace whose first text line contains `substr`.
fn idx_of(data: &Data, substr: &str) -> usize {
    data.events
        .iter()
        .position(|t| {
            t.text
                .as_ref()
                .and_then(|v| v.first())
                .is_some_and(|line| line.contains(substr))
        })
        .unwrap_or_else(|| panic!("trace containing '{}' not found", substr))
}

fn parents_contain(data: &Data, substr: &str, expected_parent: usize) {
    let idx = idx_of(data, substr);
    let parents = data.events[idx].relation.get_parent_indices();
    assert!(
        parents.is_some_and(|p| p.contains(&expected_parent)),
        "trace {} ('{}') should have parent {} (got {:?})",
        idx,
        substr,
        expected_parent,
        parents
    );
}

#[test]
fn test_phy_associations() {
    let filename = &get_path("gnb_phy_associations.log");
    let content = std::fs::read_to_string(filename).unwrap();
    let mut file = File::new_file_content(filename.into(), content);
    let mut data: Data = Default::default();

    let mut parse_errors = Vec::new();
    while !file.full_read {
        if let Err(e) = file.get_more_data(Layers::all_debug(), &mut data) {
            parse_errors.extend(e);
        }
    }
    assert!(parse_errors.is_empty(), "Parse errors: {:?}", parse_errors);

    let rules = AssociationRules::new();
    data.compute_all_associations(&rules);

    // (a) UL traces carried by the 729.9 PUSCH
    let pusch_729_9 = idx_of(&data, "729.9 PUSCH");
    let ul_sources = [
        idx_of(&data, "LCID:4 len=214"),
        idx_of(&data, "SN=102821"),
        idx_of(&data, "SN=157827"),
        idx_of(&data, "SN=157830"),
    ];
    for &idx in &ul_sources {
        let parents = data.events[idx].relation.get_parent_indices();
        assert!(
            parents.is_some_and(|p| p.contains(&pusch_729_9)),
            "trace {} should have parent {}",
            idx,
            pusch_729_9
        );
    }

    // (b) UL PDCP further away (>10 traces) still finds its PUSCH carrier
    parents_contain(&data, "SN=157834", idx_of(&data, "729.18 PUSCH"));

    // (c) DL traces carried by the 730.1 PDSCH (not the PDCCHs)
    let pdsch_730_1 = idx_of(&data, "730.1 PDSCH");
    parents_contain(&data, "SN=82207", pdsch_730_1);
    parents_contain(&data, "SN=53313", pdsch_730_1);
    parents_contain(&data, "LCID:4 len=58 LCID:4 len=58 LCID:4 len=58 PAD:len=20", pdsch_730_1);

    // (d) the PUSCH of (a) has those sources as children
    let pusch_children = data.events[pusch_729_9]
        .relation
        .get_child_indices()
        .cloned()
        .unwrap_or_default();
    for &idx in &ul_sources {
        assert!(
            pusch_children.contains(&idx),
            "PUSCH {} should have child {}",
            pusch_729_9,
            idx
        );
    }

    // (e) MIB (PBCH, not logged) has no PHY parent; SIB1 is carried by the next harq=si PDSCH
    let mib = idx_of(&data, "BCCH-BCH-NR: MIB");
    assert!(!data.events[mib].relation.has_parent(), "MIB should have no parent");
    let pdsch_si = idx_of(&data, "736.0 PDSCH: harq=si");
    parents_contain(&data, "BCCH-NR: SIB1", pdsch_si);

    // (f) PHY traces themselves have no parent
    for (idx, trace) in data.events.iter().enumerate() {
        if trace.layer == tramex_tools::interface::layer::Layer::PHY {
            assert!(!trace.relation.has_parent(), "PHY trace {} should have no parent", idx);
        }
    }
}

#[test]
fn test_ue_phy_associations() {
    let filename = &get_path("ue_phy_associations.log");
    let content = std::fs::read_to_string(filename).unwrap();
    let mut file = File::new_file_content(filename.into(), content);
    let mut data: Data = Default::default();

    let mut parse_errors = Vec::new();
    while !file.full_read {
        if let Err(e) = file.get_more_data(Layers::all_debug(), &mut data) {
            parse_errors.extend(e);
        }
    }
    assert!(parse_errors.is_empty(), "Parse errors: {:?}", parse_errors);

    // The log is a UE export: search directions must follow the UE perspective
    assert_eq!(data.metadata.source, Some(tramex_tools::interface::types::SourceLog::UE));
    let mut rules = AssociationRules::new();
    rules.set_perspective(data.metadata.source.unwrap_or_default());
    data.compute_all_associations(&rules);

    // SIB1 is received: its harq=si PDSCH carrier is logged just before it
    let pdsch_si = idx_of(&data, "176.0 PDSCH: harq=si");
    parents_contain(&data, "BCCH-NR: SIB1", pdsch_si);

    // MIB is carried on PBCH which is not logged: no PHY parent
    let mib = idx_of(&data, "BCCH-BCH-NR: MIB");
    assert!(!data.events[mib].relation.has_parent(), "MIB should have no parent");

    // UL sent at 10:34:51.073: the PUSCH carrier is logged after the SDUs
    let pusch_180_19 = idx_of(&data, "180.19 PUSCH");
    parents_contain(&data, "PDCP] UL 0001 SRB1 SN=0", pusch_180_19);
    parents_contain(&data, "RLC] UL 0001 SRB1 D/C=1 P=1 SI=00 SN=0", pusch_180_19);
    parents_contain(&data, "LCID:1 len=86", pusch_180_19);

    // DL received at 10:34:51.081: the PDSCH carrier is logged before the SDUs (not the PDCCH)
    let pdsch_181_10 = idx_of(&data, "181.10 PDSCH");
    parents_contain(&data, "LCID:1 len=11", pdsch_181_10);
    parents_contain(&data, "RLC] DL 0001 SRB1 D/C=1 P=1 SI=00 SN=0", pdsch_181_10);
    parents_contain(&data, "PDCP] DL 0001 SRB1 SN=0", pdsch_181_10);
}

/// Every trace of `content`, before any association
fn load_text(content: &str) -> Data {
    let mut file = File::new_file_content("capture.log".into(), content.to_string());
    let mut data = Data::default();
    while !file.full_read {
        file.get_more_data(Layers::all_debug(), &mut data).expect("log loads");
    }
    data
}

/// A UE capture: an UL RLC row at 10:00:00.000, `others` rows of other layers, and a
/// PUSCH logged at `pusch_time`
fn ue_rlc_then_pusch(others: usize, pusch_time: &str) -> String {
    let other = "10:00:00.000 [RLC] DL 0001 DRB1 D/C=1 P=0 SI=00 SN=1\n".repeat(others);
    format!(
        "# lteue version 2026-06-12\n\
         10:00:00.000 [RLC] UL 0001 SRB2 D/C=1 P=1 SI=00 SN=0\n\
         {other}\
         {pusch_time} [PHY] UL 0001 00 479f   376.8 PUSCH: harq=0 prb=73:30 symb=0:14 CW0: tb_len=4033 mod=8 rv_idx=0 retx=0\n"
    )
}

/// Rules for a UE capture
fn ue_rules() -> AssociationRules {
    let mut rules = AssociationRules::new();
    rules.set_perspective(SourceLog::UE);
    rules
}

#[test]
fn the_phy_carrier_is_searched_by_time_not_by_number_of_traces() {
    // Many rows between the message and its carrier, but only 4 ms
    let mut data = load_text(&ue_rlc_then_pusch(500, "10:00:00.004"));
    data.compute_all_associations(&ue_rules());
    assert_eq!(data.events[0].relation.parent, AssociationStatus::Found(vec![501]));

    // The very next row, but too late to carry the message
    let mut data = load_text(&ue_rlc_then_pusch(0, "10:00:00.051"));
    data.compute_all_associations(&ue_rules());
    assert_eq!(data.events[0].relation.parent, AssociationStatus::NotFound);

    // The window can be changed
    let mut rules = AssociationRules::with_windows(24, 51);
    rules.set_perspective(SourceLog::UE);
    let mut data = load_text(&ue_rlc_then_pusch(0, "10:00:00.051"));
    data.compute_all_associations(&rules);
    assert_eq!(data.events[0].relation.parent, AssociationStatus::Found(vec![1]));
}

#[test]
fn the_phy_carrier_is_found_over_midnight() {
    let content = ue_rlc_then_pusch(0, "00:00:00.002").replace("10:00:00.000", "23:59:59.998");
    let mut data = load_text(&content);
    data.compute_all_associations(&ue_rules());
    assert_eq!(data.events[0].relation.parent, AssociationStatus::Found(vec![1]));
}

/// A search for the carrier waits until 50 ms of traces are loaded after the message
#[test]
fn a_message_waits_for_its_phy_window() {
    let all = load_text(&ue_rlc_then_pusch(100, "10:00:00.051"));
    let mut associator = Associator::new();
    let mut loaded = all.events[..101].to_vec();
    associator.advance(&mut loaded, &ue_rules(), 0, &all.metadata);
    assert_eq!(loaded[0].relation.parent, AssociationStatus::Pending);

    loaded.push(all.events[101].clone());
    let updated = associator.advance(&mut loaded, &ue_rules(), 101, &all.metadata);
    assert_eq!(loaded[0].relation.parent, AssociationStatus::NotFound);
    assert!(updated.contains(&0), "the settled message is reported");
}

#[test]
fn core_messages_have_no_phy_carrier() {
    let data = load_text("10:00:00.000 [NAS] UL 0001 5GMM: Registration request\n");
    let status = |perspective| {
        TraceMatcher::find_relative(
            0,
            &data.events,
            &CaptureOrder::default(),
            &ToPhyRule::new(Layer::NAS),
            perspective,
        )
    };
    assert_eq!(status(SourceLog::MME), AssociationStatus::NotApplicable);
    assert_eq!(status(SourceLog::ENB), AssociationStatus::NotFound);
}
