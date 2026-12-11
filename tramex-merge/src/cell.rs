//! The radio cell each Capture describes in its header comments.

use tramex_tools::interface::parse_config::FileMetadata;

use crate::MergeError;

/// Numerologies whose slot grid the merger supports
const SUPPORTED_NUMEROLOGIES: [u8; 2] = [0, 1];

/// Cell described by the header comments of a Capture
fn cell_of(lines: &[&str]) -> FileMetadata {
    let header: Vec<String> = lines
        .iter()
        .take_while(|line| line.starts_with('#'))
        .map(|line| (*line).to_string())
        .collect();
    FileMetadata::parse_from_lines(&header)
}

/// Fail when the UE Capture gives `name` and it differs from the gNB's
///
/// # Errors
///
/// The values differ.
fn same_value<T: PartialEq + std::fmt::Display>(name: &str, ue: Option<T>, gnb: T) -> Result<(), MergeError> {
    match ue {
        Some(ue) if ue != gnb => Err(MergeError::DifferentCells {
            reason: format!("{name} {ue} in the UE capture, {gnb} in the gNB capture"),
        }),
        _ => Ok(()),
    }
}

/// Check that the gNB Capture describes a cell the merger supports and that the
/// UE Capture, where its header describes one, describes the same cell.
///
/// # Errors
///
/// Fails when the gNB header lacks the PCI, the ARFCN or the numerology, when
/// the UE header gives a different one, or when the numerology is neither 0 nor 1.
pub(crate) fn check_same_cell(ue_lines: &[&str], gnb_lines: &[&str]) -> Result<(), MergeError> {
    let (ue, gnb) = (cell_of(ue_lines), cell_of(gnb_lines));
    let required = |missing: &'static str| MergeError::MissingCell { missing };
    let pci = gnb.pci.ok_or_else(|| required("PCI"))?;
    let arfcn = gnb.arfcn.ok_or_else(|| required("ARFCN"))?;
    let mu = gnb.dl_mu.ok_or_else(|| required("numerology"))?;
    if !SUPPORTED_NUMEROLOGIES.contains(&mu) {
        return Err(MergeError::DifferentCells {
            reason: format!("numerology {mu} is not supported (only 0 and 1)"),
        });
    }
    same_value("PCI", ue.pci, pci)?;
    same_value("ARFCN", ue.arfcn, arfcn)?;
    same_value("numerology", ue.dl_mu, mu)
}
