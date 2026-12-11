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

/// Check that the UE and gNB Captures describe one cell the merger supports.
/// A value only one Capture gives is not compared.
///
/// # Errors
///
/// Fails when the PCI, the ARFCN or the numerology differ, or when a numerology
/// is neither 0 nor 1.
pub(crate) fn check_same_cell(ue_lines: &[&str], gnb_lines: &[&str]) -> Result<(), MergeError> {
    let (ue, gnb) = (cell_of(ue_lines), cell_of(gnb_lines));
    let differ = |name: &str, ue: Option<String>, gnb: Option<String>| match (ue, gnb) {
        (Some(ue), Some(gnb)) if ue != gnb => Err(MergeError::DifferentCells {
            reason: format!("{name} {ue} in the UE capture, {gnb} in the gNB capture"),
        }),
        _ => Ok(()),
    };
    differ("PCI", ue.pci.map(|pci| pci.to_string()), gnb.pci.map(|pci| pci.to_string()))?;
    differ(
        "ARFCN",
        ue.arfcn.map(|arfcn| arfcn.to_string()),
        gnb.arfcn.map(|arfcn| arfcn.to_string()),
    )?;
    differ(
        "numerology",
        ue.dl_mu.map(|mu| mu.to_string()),
        gnb.dl_mu.map(|mu| mu.to_string()),
    )?;
    if let Some(mu) = [ue.dl_mu, gnb.dl_mu]
        .into_iter()
        .flatten()
        .find(|mu| !SUPPORTED_NUMEROLOGIES.contains(mu))
    {
        return Err(MergeError::DifferentCells {
            reason: format!("numerology {mu} is not supported (only 0 and 1)"),
        });
    }
    Ok(())
}
