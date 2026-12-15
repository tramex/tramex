//! Capture info window: the metadata of the open source, and the `CellState` in force at the focused trace

use crate::event_system::Application;
use crate::theme::ThemeColors;
use tramex_tools::interface::cell_state::CellState;
use tramex_tools::interface::cell_state::identity::{NasIdentity, TaiInfo};
use tramex_tools::interface::cell_state::ran_config::{Nssai, RanConfig};
use tramex_tools::interface::coreset::{CceRegMapping, PdcchConfig};
use tramex_tools::interface::interface_file::merged::node_label;
use tramex_tools::interface::parse_config::FileMetadata;

/// Label and value of one field
type Row = (String, String);

/// Tabs of the window
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateTab {
    /// Metadata of the source
    #[default]
    Metadata,
    /// Cell state at the focused trace
    CellState,
}

/// Capture info window
#[derive(Debug, Default)]
pub struct StateWindow {
    /// Whether the window is shown
    open: bool,
    /// Active tab
    tab: StateTab,
}

impl StateWindow {
    /// Open the window on `tab`
    pub fn open(&mut self, tab: StateTab) {
        self.open = true;
        self.tab = tab;
    }

    /// Show the window
    pub fn show(&mut self, ctx: &egui::Context, application: &Application) {
        let tab = &mut self.tab;
        egui::Window::new("Capture info")
            .open(&mut self.open)
            .resizable([true, true])
            .default_pos([280.0, 70.0])
            .default_size([460.0, 520.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(tab, StateTab::Metadata, "Metadata");
                    ui.selectable_value(tab, StateTab::CellState, "Cell state");
                });
                ui.separator();
                egui::ScrollArea::both()
                    .id_salt(*tab)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match tab {
                        StateTab::Metadata => rows_ui(ui, "metadata", &metadata_rows(application.metadata())),
                        StateTab::CellState => cell_state_ui(ui, application),
                    });
            });
    }
}

/// Show fields as a two-column grid
fn rows_ui(ui: &mut egui::Ui, id: &str, rows: &[Row]) {
    let colors = ThemeColors::get(ui);
    if rows.is_empty() {
        ui.label(egui::RichText::new("Nothing known at this point").color(colors.text_weak));
        return;
    }
    egui::Grid::new(("state_rows", id))
        .num_columns(2)
        .spacing([20.0, 4.0])
        .show(ui, |ui| {
            for (label, value) in rows {
                ui.label(egui::RichText::new(label).strong().color(colors.text_strong));
                ui.add(egui::Label::new(value).extend());
                ui.end_row();
            }
        });
}

/// Show the state in force at the focused trace, one section after the other
fn cell_state_ui(ui: &mut egui::Ui, application: &Application) {
    let colors = ThemeColors::get(ui);
    let index = application.current_index();
    let state = application.cell_state();
    ui.label(egui::RichText::new(format!("In force at event {index}")).color(colors.text_weak));

    let sections = [
        ("RRC and bearers", connection_rows(state, index)),
        (
            "RAN config",
            state.ran_config.history.at(index).map_or_else(Vec::new, ran_config_rows),
        ),
        (
            "Identity",
            state.identity.history.at(index).map_or_else(Vec::new, identity_rows),
        ),
        ("PDCCH: cell", state.pdcch.cell_at(index).map_or_else(Vec::new, pdcch_rows)),
    ];
    for (title, rows) in &sections {
        egui::CollapsingHeader::new(*title)
            .default_open(true)
            .show(ui, |ui| rows_ui(ui, title, rows));
    }

    let focused_ue = application
        .current_event()
        .and_then(|event| Some((event.node().map(node_label), event.ue_id?)));
    let ues = state.pdcch.ues_at(index);
    egui::CollapsingHeader::new(format!("PDCCH: UEs ({})", ues.len()))
        .id_salt("pdcch_ues")
        .default_open(true)
        .show(ui, |ui| {
            if ues.is_empty() {
                rows_ui(ui, "pdcch_ues", &[]);
            }
            for (&(node, ue), config) in &ues {
                let name = match node {
                    Some(node) => format!("{node} {ue:04x}"),
                    None => format!("{ue:04x}"),
                };
                // The UE of the focused trace is highlighted and unfolded
                let is_focused = focused_ue == Some((node, ue));
                let mut title = egui::RichText::new(&name);
                if is_focused {
                    title = title.strong().color(colors.accent);
                }
                egui::CollapsingHeader::new(title)
                    .id_salt(("pdcch_ue", node, ue, is_focused))
                    .default_open(is_focused)
                    .show(ui, |ui| rows_ui(ui, &name, &pdcch_rows(config)));
            }
        });
}

/// Fields of the metadata that are known
fn metadata_rows(metadata: &FileMetadata) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![("Technology".into(), metadata.technology.to_string())];
    let mut add = |label: &str, value: Option<String>| rows.extend(value.map(|value| (label.to_string(), value)));
    add("Node", metadata.source.map(|node| node_label(node).to_string()));
    add("Version", metadata.version.clone());
    add("Started on", metadata.started_on.clone());
    add("Rotated on", metadata.rotated_on.clone());
    add("PCI", metadata.pci.map(|v| v.to_string()));
    add("Mode", metadata.mode.clone());
    add("ARFCN", metadata.arfcn.map(|v| v.to_string()));
    add("Resource blocks", metadata.n_rb.map(|v| v.to_string()));
    add("DL numerology (dl_mu)", metadata.dl_mu.map(|v| v.to_string()));
    add("SSB numerology (ssb_mu)", metadata.ssb_mu.map(|v| v.to_string()));
    add(
        "CORESET0 PRBs (start:length)",
        metadata.coreset0_prb.map(|(start, length)| format!("{start}:{length}")),
    );
    add("CORESET0 index", metadata.coreset0_idx.map(|v| v.to_string()));
    add("I/O mode", metadata.io_mode.clone());
    for ssb in &metadata.ssb_info {
        add("SSB", Some(ssb.clone()));
    }
    add("Cell", metadata.cell_info.clone());
    rows
}

/// RRC connection state and radio bearers at `index`
fn connection_rows(state: &CellState, index: usize) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(rrc) = state.rrc.history.at(index) {
        rows.push(("RRC state".to_string(), format!("{:?}", rrc.state)));
        let message = rrc.canal_msg.clone().unwrap_or_else(|| "none (inferred from traffic)".into());
        rows.push(("Last RRC message".to_string(), message));
    }
    if let Some(bearers) = state.bearers.history.at(index) {
        rows.push(("SRB".to_string(), format!("{:?}", bearers.srb)));
        rows.push(("DRB".to_string(), format!("{:?}", bearers.drb)));
    }
    rows
}

/// SIB fields, then the network slices
fn ran_config_rows(config: &RanConfig) -> Vec<Row> {
    let sibs = [
        ("SIB1", &config.sib1_fields),
        ("SIB2", &config.sib2_fields),
        ("SIB3", &config.sib3_fields),
    ];
    sibs.into_iter()
        .flat_map(|(sib, fields)| {
            fields
                .iter()
                .map(move |(name, value)| (format!("{sib} {name}"), value.clone()))
        })
        .chain(nssai_row("Allowed NSSAI", &config.allowed_nssai))
        .chain(nssai_row("Configured NSSAI", &config.configured_nssai))
        .collect()
}

/// Network slices on one line, if there are any
fn nssai_row(label: &str, list: &[Nssai]) -> Option<Row> {
    let slices: Vec<String> = list
        .iter()
        .map(|nssai| {
            let sst = nssai.sst.as_deref().unwrap_or("?");
            match &nssai.sd {
                Some(sd) => format!("SST={sst} SD={sd}"),
                None => format!("SST={sst}"),
            }
        })
        .collect();
    (!slices.is_empty()).then(|| (label.to_string(), slices.join(", ")))
}

/// Identity fields that are known, 4G then 5G
fn identity_rows(id: &NasIdentity) -> Vec<Row> {
    let tai = |tai: &TaiInfo| {
        tai.raw_data.clone().or_else(|| {
            (!tai.tacs.is_empty()).then(|| {
                let plmn = [&tai.mcc, &tai.mnc].map(|part| part.as_deref().unwrap_or("?")).join("-");
                format!("{plmn}, TAC {}", tai.tacs.join(", "))
            })
        })
    };
    let mut rows: Vec<Row> = [
        ("PDN type", id.lte_pdn_type.clone()),
        ("PDN IPv4", id.lte_pdn_ipv4.clone()),
        ("PDN IPv6", id.lte_pdn_ipv6.clone()),
        ("APN", id.lte_apn.clone()),
        ("DNS IPv4", id.lte_dns_ipv4.clone()),
        ("DNS IPv6", id.lte_dns_ipv6.clone()),
        ("GUTI MCC", id.lte_guti_mcc.clone()),
        ("GUTI MNC", id.lte_guti_mnc.clone()),
        ("MME group ID", id.lte_mme_group_id.clone()),
        ("MME code", id.lte_mme_code.clone()),
        ("M-TMSI", id.lte_m_tmsi.clone()),
        ("TAI", tai(&id.lte_tai_info)),
        ("PDU session type", id.nr_pdu_session_type.clone()),
        ("PDU IPv4", id.nr_pdu_ipv4.clone()),
        ("PDU IPv6", id.nr_pdu_ipv6.clone()),
        ("DNN", id.nr_dnn.clone()),
        ("DNS IPv4", id.nr_dns_ipv4.clone()),
        ("5G-GUTI MCC", id.nr_guti_mcc.clone()),
        ("5G-GUTI MNC", id.nr_guti_mnc.clone()),
        ("AMF region ID", id.nr_guti_amf_region_id.clone()),
        ("AMF set ID", id.nr_guti_amf_set_id.clone()),
        ("AMF pointer", id.nr_guti_amf_pointer.clone()),
        ("5G-TMSI", id.nr_guti_5g_tmsi.clone()),
        ("TAI", tai(&id.nr_tai_info)),
        ("Session AMBR DL", id.nr_session_ambr_dl.clone()),
        ("Session AMBR UL", id.nr_session_ambr_ul.clone()),
        ("5QI", id.nr_fiveqi.clone()),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some((label.to_string(), value?)))
    .collect();
    for rule in &id.nr_qos_rules {
        let value = |field: &Option<String>| field.clone().unwrap_or_else(|| "?".into());
        rows.push((
            format!("QoS rule {}", value(&rule.identifier)),
            format!(
                "QFI {}, precedence {}, DQR {}",
                value(&rule.qfi),
                value(&rule.precedence),
                value(&rule.dqr)
            ),
        ));
    }
    rows
}

/// Search spaces then CORESETs of a PDCCH configuration, by id
fn pdcch_rows(config: &PdcchConfig) -> Vec<Row> {
    let mut search_spaces: Vec<_> = config.search_spaces.iter().collect();
    search_spaces.sort();
    let mut coresets: Vec<_> = config.coresets.iter().collect();
    coresets.sort_by_key(|(id, _)| **id);

    let mut rows: Vec<Row> = search_spaces
        .into_iter()
        .map(|(id, (coreset, symbol))| (format!("Search space {id}"), format!("CORESET {coreset}, symbol {symbol}")))
        .collect();
    rows.extend(coresets.into_iter().map(|(id, coreset)| {
        let mapping = match coreset.mapping {
            CceRegMapping::NonInterleaved => "non-interleaved".to_string(),
            CceRegMapping::Interleaved {
                bundle_size,
                interleaver_size,
                shift,
            } => format!("interleaved (L={bundle_size}, R={interleaver_size}, shift={shift})"),
        };
        (
            format!("CORESET {id}"),
            format!("PRB {}, {} symbol(s), {mapping}", prb_ranges(&coreset.prbs), coreset.n_symb),
        )
    }));
    rows
}

/// Increasing PRBs as ranges, such as `0-5, 12-17`
fn prb_ranges(prbs: &[u16]) -> String {
    prbs.chunk_by(|a, b| a + 1 == *b)
        .filter_map(|run| Some(format!("{}-{}", run.first()?, run.last()?)))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::event_system::FileSource;
    use tramex_tools::data::AdditionalInfos;
    use tramex_tools::interface::interface_file::file_handler::File;

    #[test]
    fn prbs_are_shown_as_ranges() {
        assert_eq!(prb_ranges(&[0, 1, 2, 6, 7]), "0-2, 6-7");
        assert_eq!(prb_ranges(&[]), "");
    }

    #[test]
    fn the_state_shown_is_the_one_at_the_focused_trace() {
        // The JSON header of this capture says dl_mu=2, which has no supported CORESET0: use its "# Cell" value
        let text = include_str!("../../tramex-tools/tests/gnb-test-1.log").replace("\"dl_mu\":2", "\"dl_mu\":1");
        let mut application = Application::new();
        application.set_data_source(Box::new(FileSource::from_file(File::new("gnb.log".into(), text))));
        while application.has_more_data() {
            let _ = application.request_more_data();
            let _ = application.update();
        }
        let setup = application
            .events()
            .iter()
            .position(
                |event| matches!(&event.additional_infos, AdditionalInfos::RRCInfos(rrc) if rrc.canal_msg == "RRC setup"),
            )
            .unwrap();
        let state = application.cell_state();
        let ues = |index| state.pdcch.ues_at(index).len();
        assert_eq!((ues(setup - 1), ues(setup)), (0, 1));

        // CORESET0 comes from the header ("coreset0_prb=3:48 coreset0_idx=10"): known from the first trace
        let cell = pdcch_rows(state.pdcch.cell_at(0).unwrap());
        assert_eq!(cell[0], ("Search space 0".to_string(), "CORESET 0, symbol 0".to_string()));
        assert!(cell[1].1.starts_with("PRB 3-50, 1 symbol(s), interleaved"), "{cell:?}");

        let srb = |index| connection_rows(state, index).into_iter().find(|(label, _)| label == "SRB");
        assert_eq!(srb(setup), Some(("SRB".to_string(), "Srb1".to_string())));
        assert_ne!(srb(setup - 1), srb(setup));
    }
}
