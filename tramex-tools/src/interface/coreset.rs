//! CORESETs, search spaces and PDCCH CCE-to-resource mapping
//! (TS 38.213 §10.1 and §13, TS 38.211 §7.3.2.2, TS 38.331 `PDCCH-Config`)

use crate::interface::parse_config::FileMetadata;
use serde_json::Value;
use std::collections::HashMap;

/// REGs per CCE
const REGS_PER_CCE: u16 = 6;

/// CCE-to-REG mapping of a CORESET
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CceRegMapping {
    /// CCE j uses REG bundle j (bundle size 6)
    NonInterleaved,
    /// REG bundles are spread over the CORESET by a block interleaver
    Interleaved {
        /// REG bundle size L
        bundle_size: u16,
        /// Interleaver size R
        interleaver_size: u16,
        /// Interleaver shift n_shift
        shift: u16,
    },
}

/// A CORESET: the PRBs and symbols where PDCCHs can be sent
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coreset {
    /// PRBs of the CORESET in increasing order (not necessarily contiguous)
    pub prbs: Vec<u16>,
    /// Number of OFDM symbols (1 to 3)
    pub n_symb: u16,
    /// CCE-to-REG mapping
    pub mapping: CceRegMapping,
}

impl Coreset {
    /// Build CORESET0 from the `coreset0_prb` / `coreset0_idx` header fields.
    ///
    /// The duration comes from TS 38.213 Tables 13-1 (SSB/PDCCH 15/15 kHz) and 13-4 (30/30 kHz);
    /// other SCS combinations are not supported. The table PRB count must match `coreset0_prb`.
    pub fn coreset0(metadata: &FileMetadata) -> Option<Self> {
        let (prb_start, n_rb) = metadata.coreset0_prb?;
        let (table_rb, n_symb) = match (metadata.ssb_mu?, metadata.dl_mu?, metadata.coreset0_idx?) {
            (0, 0, 0..=2) | (1, 1, 0..=4) => (24, 2),
            (0, 0, 3..=5) | (1, 1, 5..=9) => (24, 3),
            (0, 0, 6..=8) | (1, 1, 10..=12) => (48, 1),
            (0, 0, 9..=11) | (1, 1, 13..=15) => (48, 2),
            (0, 0, 12..=14) => (48, 3),
            _ => return None,
        };
        // CORESET0 is always interleaved with L=6, R=2, n_shift=PCI (TS 38.211 §7.3.2.2)
        let mapping = CceRegMapping::Interleaved {
            bundle_size: 6,
            interleaver_size: 2,
            shift: metadata.pci?,
        };
        (table_rb == n_rb).then(|| Self {
            prbs: (prb_start..prb_start + n_rb).collect(),
            n_symb,
            mapping,
        })
    }

    /// (PRB, symbol) cells of a PDCCH using `al` CCEs from `cce_index`, the CORESET starting at `first_symb`.
    pub fn pdcch_cells(&self, cce_index: u16, al: u16, first_symb: u16) -> Vec<(u16, u16)> {
        let (bundle_size, interleaver) = match self.mapping {
            CceRegMapping::NonInterleaved => (REGS_PER_CCE, None),
            CceRegMapping::Interleaved {
                bundle_size,
                interleaver_size,
                shift,
            } => (bundle_size, Some((interleaver_size, shift))),
        };
        if bundle_size == 0 || self.n_symb == 0 || interleaver.is_some_and(|(r, _)| r == 0) {
            return Vec::new();
        }
        let n_bundles = self.prbs.len() as u16 * self.n_symb / bundle_size;
        // Bundle x lands at f(x): x itself, or (r·C + c + n_shift) mod n_bundles with x = c·R + r
        let interleave = |x: u16| match interleaver {
            None => x,
            Some((r_size, shift)) => ((x % r_size) * (n_bundles / r_size) + x / r_size + shift) % n_bundles,
        };
        let bundles_per_cce = REGS_PER_CCE / bundle_size;
        (cce_index..cce_index.saturating_add(al))
            .flat_map(|cce| (0..bundles_per_cce).map(move |i| cce * bundles_per_cce + i))
            .filter(|&x| x < n_bundles)
            .flat_map(|x| {
                let bundle = interleave(x);
                bundle * bundle_size..(bundle + 1) * bundle_size
            })
            // REGs are numbered time-first: REG k is on the (k / n_symb)-th PRB, symbol k % n_symb
            .map(|reg| (self.prbs[usize::from(reg / self.n_symb)], first_symb + reg % self.n_symb))
            .collect()
    }
}

/// Search spaces and CORESETs configured by RRC: SIB1 `pdcch-ConfigCommon` or a UE's `pdcch-Config`
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdcchConfig {
    /// searchSpaceId → (controlResourceSetId, first monitored symbol)
    pub search_spaces: HashMap<u8, (u8, u16)>,
    /// controlResourceSetId → CORESET (CORESET0 is not stored here: it comes from the MIB)
    pub coresets: HashMap<u8, Coreset>,
}

impl PdcchConfig {
    /// Apply the PDCCH configuration found in an RRC message (as JSON), returning true if there was one.
    ///
    /// Entries are added or modified by id and released ones are removed, so a reconfiguration is
    /// applied as a delta. Only the first `pdcch-Config` is used, i.e. a single (initial) BWP.
    /// `bwp_start` is the first PRB of that BWP, `pci` the default interleaver shift.
    pub fn apply_rrc(&mut self, rrc: &Value, bwp_start: u16, pci: Option<u16>) -> bool {
        let mut found = false;
        for key in ["pdcch-ConfigCommon", "pdcch-Config"] {
            // Both are SetupRelease: only `setup` carries a configuration
            let Some(cfg) = find_key(rrc, key).and_then(|v| v.get("setup")) else {
                continue;
            };
            found = true;
            for cs in list(cfg, "controlResourceSetToAddModList").chain(cfg.get("commonControlResourceSet")) {
                if let (Some(id), Some(coreset)) = (
                    cs.get("controlResourceSetId").and_then(as_u8),
                    parse_coreset(cs, bwp_start, pci),
                ) {
                    self.coresets.insert(id, coreset);
                }
            }
            for ss in list(cfg, "searchSpacesToAddModList").chain(list(cfg, "commonSearchSpaceList")) {
                let Some(id) = ss.get("searchSpaceId").and_then(as_u8) else {
                    continue;
                };
                // These fields are "Need M": absent in a modification means unchanged
                let previous = self.search_spaces.get(&id).copied();
                let first_symb = ss
                    .get("monitoringSymbolsWithinSlot")
                    .and_then(bits)
                    .and_then(|b| b.find('1'))
                    .map(|i| i as u16)
                    .or(previous.map(|p| p.1))
                    .unwrap_or(0);
                if let Some(coreset) = ss.get("controlResourceSetId").and_then(as_u8).or(previous.map(|p| p.0)) {
                    self.search_spaces.insert(id, (coreset, first_symb));
                }
            }
            for id in list(cfg, "controlResourceSetToReleaseList").filter_map(as_u8) {
                self.coresets.remove(&id);
            }
            for id in list(cfg, "searchSpacesToReleaseList").filter_map(as_u8) {
                self.search_spaces.remove(&id);
            }
        }
        found
    }
}

/// First PRB of the initial DL BWP, decoded from SIB1 `locationAndBandwidth` (RIV, TS 38.214 §5.1.2.2.2)
pub fn initial_bwp_start(sib1: &Value) -> Option<u16> {
    const N: u64 = 275;
    let riv = find_key(sib1, "initialDownlinkBWP")?
        .get("genericParameters")?
        .get("locationAndBandwidth")?
        .as_u64()?;
    let (a, b) = (riv / N, riv % N);
    u16::try_from(if a + b < N { b } else { N - 1 - b }).ok()
}

/// Parse a `ControlResourceSet`
fn parse_coreset(cs: &Value, bwp_start: u16, pci: Option<u16>) -> Option<Coreset> {
    // Bit i of frequencyDomainResources is a group of 6 PRBs, counted from the first group inside the BWP
    let first_group = bwp_start.div_ceil(6) * 6;
    let prbs = bits(cs.get("frequencyDomainResources")?)?
        .chars()
        .enumerate()
        .filter(|&(_, bit)| bit == '1')
        .flat_map(|(i, _)| {
            let start = first_group + 6 * i as u16;
            start..start + 6
        })
        .collect();
    let mapping_type = cs.get("cce-REG-MappingType")?;
    let mapping = match mapping_type.get("interleaved") {
        None if mapping_type.get("nonInterleaved").is_some() => CceRegMapping::NonInterleaved,
        None => return None,
        Some(il) => {
            // Sizes are enumerated as "n2", "n3", "n6"
            let size = |key: &str| -> Option<u16> { il.get(key)?.as_str()?.strip_prefix('n')?.parse().ok() };
            CceRegMapping::Interleaved {
                bundle_size: size("reg-BundleSize")?,
                interleaver_size: size("interleaverSize")?,
                // shiftIndex defaults to the PCI when absent
                shift: il
                    .get("shiftIndex")
                    .and_then(Value::as_u64)
                    .and_then(|s| u16::try_from(s).ok())
                    .or(pci)?,
            }
        }
    };
    Some(Coreset {
        prbs,
        n_symb: u16::try_from(cs.get("duration")?.as_u64()?).ok()?,
        mapping,
    })
}

/// First value for `key` in a depth-first search of the JSON tree
pub(crate) fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find_key(v, key))),
        Value::Array(items) => items.iter().find_map(|v| find_key(v, key)),
        _ => None,
    }
}

/// Items of the JSON array at `key` (empty if absent)
fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// JSON number as a u8 id
pub(crate) fn as_u8(value: &Value) -> Option<u8> {
    value.as_u64().and_then(|v| u8::try_from(v).ok())
}

/// Bit string as rendered by the ASN.1 parser: `{"bits": "..."}`, or `"0b..."` when longer than 64 bits
fn bits(value: &Value) -> Option<&str> {
    value
        .get("bits")
        .and_then(Value::as_str)
        .or_else(|| value.as_str()?.strip_prefix("0b"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::asn1_parser::parse_asn1_to_json;

    fn coreset0(prb: (u16, u16), idx: u8, pci: u16) -> Option<Coreset> {
        Coreset::coreset0(&FileMetadata {
            pci: Some(pci),
            dl_mu: Some(1),
            ssb_mu: Some(1),
            coreset0_prb: Some(prb),
            coreset0_idx: Some(idx),
            ..Default::default()
        })
    }

    #[test]
    fn table_13_4_index_10_is_48_rb_one_symbol() {
        let cs = coreset0((3, 48), 10, 500).unwrap();
        assert_eq!((cs.prbs.len(), cs.prbs[0], cs.n_symb), (48, 3, 1));
        assert_eq!(coreset0((3, 24), 10, 500), None); // PRB count disagrees with the table
    }

    #[test]
    fn interleaved_cce_mapping() {
        // gnb-64.log: coreset0_prb=0:48 idx=10 pci=200, "ss_id=0 cce_index=0 al=4"
        // 8 bundles, C=4, shift=200%8=0 -> bundles 0,4,1,5
        let cs = coreset0((0, 48), 10, 200).unwrap();
        let cells = cs.pdcch_cells(0, 4, 0);
        let prbs: Vec<u16> = cells.iter().map(|&(prb, _)| prb).collect();
        let expected: Vec<u16> = [0..6, 24..30, 6..12, 30..36].into_iter().flatten().collect();
        assert_eq!(prbs, expected);
        assert!(cells.iter().all(|&(_, symb)| symb == 0));
    }

    #[test]
    fn two_symbol_coreset_is_time_first() {
        // idx 13: 48 RB x 2 symbols; each 6-REG bundle spans 3 PRBs x 2 symbols
        let cs = coreset0((0, 48), 13, 0).unwrap();
        assert_eq!(cs.pdcch_cells(0, 1, 0), vec![(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
    }

    #[test]
    fn sib1_common_search_space_points_to_coreset0() {
        // Excerpt of gnb-64.log SIB1
        let sib1 = parse_asn1_to_json(
            r"{
              initialDownlinkBWP {
                genericParameters { locationAndBandwidth 13750, subcarrierSpacing kHz30 },
                pdcch-ConfigCommon setup: {
                  commonSearchSpaceList {
                    { searchSpaceId 1, controlResourceSetId 0, monitoringSymbolsWithinSlot '10000000000000'B }
                  },
                  searchSpaceSIB1 0,
                  ra-SearchSpace 1
                }
              }
            }",
        )
        .unwrap();
        assert_eq!(initial_bwp_start(&sib1), Some(0)); // RIV 13750 = 51 PRBs from PRB 0
        let mut cfg = PdcchConfig::default();
        assert!(cfg.apply_rrc(&sib1, 0, Some(200)));
        assert_eq!(cfg.search_spaces.get(&1), Some(&(0, 0)));
        assert!(cfg.coresets.is_empty());
    }

    #[test]
    fn rrc_setup_ue_specific_coreset() {
        // Excerpt of gnb-64.log RRC setup: CORESET2 = 8 groups of 6 PRBs, 1 symbol, non-interleaved
        let setup = parse_asn1_to_json(
            r"{
              initialDownlinkBWP {
                pdcch-Config setup: {
                  controlResourceSetToAddModList {
                    {
                      controlResourceSetId 2,
                      frequencyDomainResources '111111110000000000000000000000000000000000000'B,
                      duration 1,
                      cce-REG-MappingType nonInterleaved: NULL,
                      precoderGranularity sameAsREG-bundle
                    }
                  },
                  searchSpacesToAddModList {
                    { searchSpaceId 2, controlResourceSetId 2, monitoringSymbolsWithinSlot '10000000000000'B }
                  }
                }
              }
            }",
        )
        .unwrap();
        let mut cfg = PdcchConfig::default();
        assert!(cfg.apply_rrc(&setup, 0, Some(200)));
        assert_eq!(cfg.search_spaces.get(&2), Some(&(2, 0)));
        let cs = &cfg.coresets[&2];
        assert_eq!((cs.prbs.len(), cs.n_symb, cs.mapping), (48, 1, CceRegMapping::NonInterleaved));
        // Non-interleaved: "cce_index=2 al=2" -> CCEs 2-3 -> PRBs 12-23
        let prbs: Vec<u16> = cs.pdcch_cells(2, 2, 0).iter().map(|&(prb, _)| prb).collect();
        assert_eq!(prbs, (12..24).collect::<Vec<_>>());

        // A reconfiguration releasing the search space is applied as a delta
        let release = parse_asn1_to_json(r"{ pdcch-Config setup: { searchSpacesToReleaseList { 2 } } }").unwrap();
        assert!(cfg.apply_rrc(&release, 0, Some(200)));
        assert!(cfg.search_spaces.is_empty());
        assert!(cfg.coresets.contains_key(&2));
    }
}
