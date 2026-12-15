use std::path::Path;
use tramex_tools::data::{AdditionalInfos, Data};
use tramex_tools::interface::cell_state::CellState;
use tramex_tools::interface::interface_file::file_handler::File;
use tramex_tools::interface::interface_file::merged::MergedContext;
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::types::SourceLog;

#[test]
fn rrc_setup_of_a_real_log_configures_ue_search_space() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gnb-test-1.log");
    let mut file = File::new_file_content(path.clone(), std::fs::read_to_string(path).unwrap());
    let mut data = Data::default();
    while !file.full_read {
        let _ = file.get_more_data(Layers::all_debug(), &mut data);
    }

    let is_setup = |e: &tramex_tools::data::Trace| matches!(&e.additional_infos, AdditionalInfos::RRCInfos(rrc) if rrc.canal_msg == "RRC setup");
    let setup = data.events.iter().find(|e| is_setup(e)).unwrap();
    let ue = setup.ue_id;
    let mut state = CellState::default();

    // Search space 2 is unknown until the RRC setup is applied: nothing is guessed
    assert!(state.pdcch.cells(None, ue, 2, 4, 2).is_empty());
    state.apply(setup, 7);
    // CORESET2 is 48 PRBs, 1 symbol, non-interleaved: "ss_id=2 cce_index=4 al=2" -> CCEs 4-5 -> PRBs 24-35, symbol 0
    assert_eq!(
        state.pdcch.cells(None, ue, 2, 4, 2),
        (24..36).map(|prb| (prb, 0)).collect::<Vec<_>>()
    );
    // The configuration is in force from the RRC setup on, not before
    assert!(state.pdcch.ues_at(6).is_empty());
    let ues = state.pdcch.ues_at(7);
    let config = ues.get(&(None, ue.unwrap())).unwrap();
    assert_eq!(config.search_spaces.get(&2), Some(&(2, 0)));
    // Another UE does not see this configuration
    assert!(state.pdcch.cells(None, ue.map(|u| u + 1), 2, 4, 2).is_empty());
}

#[test]
fn in_a_merged_log_the_rrc_setup_of_the_ue_capture_configures_the_ue_rows() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gnb-test-1.log");
    let mut file = File::new_file_content(path.clone(), std::fs::read_to_string(path).unwrap());
    let mut data = Data::default();
    while !file.full_read {
        let _ = file.get_more_data(Layers::all_debug(), &mut data);
    }
    let is_setup = |e: &tramex_tools::data::Trace| matches!(&e.additional_infos, AdditionalInfos::RRCInfos(rrc) if rrc.canal_msg == "RRC setup");
    // The same RRC setup, as a row of the UE Capture of a merged log
    let mut setup = data.events.iter().find(|e| is_setup(e)).unwrap().clone();
    setup.merged = Some(Box::new(MergedContext {
        node: SourceLog::UE,
        line: 1,
        counterpart: None,
        fields: Vec::new(),
    }));
    let ue = setup.ue_id;
    let mut state = CellState::default();
    state.apply(&setup, 0);

    // UE rows find their search space 2; gNB rows with the same ue_id do not (ue_ids are per Node)
    assert_eq!(
        state.pdcch.cells(Some(SourceLog::UE), ue, 2, 4, 2),
        (24..36).map(|prb| (prb, 0)).collect::<Vec<_>>()
    );
    assert!(state.pdcch.cells(Some(SourceLog::ENB), ue, 2, 4, 2).is_empty());
}
