# The gNB order sets the display; each Capture order sets its associations

**Status:** accepted (2026-12-11)

## Context

A merged log shows one row order, but its three **Captures** disagree about it. The UE and the gNB log the same PDSCH/PUSCH at different moments, and each Node logs encapsulation and decapsulation in its own order. For example, a UE logs its UL MAC row *before* the PUSCH that carries it, while the gNB logs its received data *after* the PUSCH. When two **Anchors** cross (the UE logged them in one order and the gNB in the other), no single order can respect both **Captures**. On the reference exports, 218 of 1,909 Anchors cross.

Tramex's association walks the rows next to a row in file order to find its carrier, so the order also decides the links.

## Decision

- **Display:** the merged log follows the **Backbone** (gNB) order. **Merged rows** sit at the gNB row's position. Other UE and core rows stay after the Anchor they follow in their own **Capture** (PHY Anchors for the UE, NGAP Anchors for the core), are placed by time, and never move past the next Anchor. (Updated by ticket 04: core rows were first placed by time only.)
- **Association:** each row is associated within its own Node's **Capture order**, not the file order. A Merged row belongs to both Nodes and appears in each Node's order at its line in that Node's Capture (`line=`, `ue_line=`, `mme_line=`). The search window counts only that Node's rows.
- **A Merged row seen from the UE:** its header is the gNB's. Two gNB-side facts are ignored when a UE row searches for its carrier:
  - the UE id, which is local to each Node (the merger already matched the RNTI);
  - a gNB `crc=FAIL` on a PUSCH: the UE still sent its data on it.

Result on the reference exports: the associations of every gNB row and every UE row are identical to those found when its Capture is loaded on its own.

## Rejected alternatives

- **Associate in file order with a carrier guard** (keep a link only if its two rows are in the same relative order as in their Capture). This was implemented first. The guard can block a wrong carrier but cannot find the right one: 3,562 UE rows lost their carrier, and 66 took a neighbouring PDSCH/PUSCH of another transmission. The spec's original wording ("the carrier comes before the row") was also wrong for data the UE sends, which precedes its PUSCH.
- **Keep every Capture order in the display and drop crossing Anchors:** this loses 11% of the Anchors, and the merged rows are the point of the merger.
- **Abort on crossing Anchors:** crossing is normal (Nodes log at different stages of processing), so almost no capture could be merged.

## Consequences

- In the display, a UE row can appear on the other side of its carrier: its link then points upward or downward differently from the UE capture loaded alone. The link is right; only the display order differs.
- Association builds a per-Node index of the merged log (one sort per Node, O(n log n)); plain logs skip it.
- State panels that replay the log in file order still read gNB rows only (ticket 01).
