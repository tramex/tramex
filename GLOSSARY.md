# Tramex

Tramex reads Amarisoft logs from one or more nodes of a 4G/5G network and shows the protocol activity they record. These terms cover how logs from several nodes are combined into one view.

## Language

### Captures and nodes

**Node**:
A network element that records a log: the UE, the gNB, or the core. The core's log is labelled "MME" even when it acts as the AMF on NGAP.
_Avoid_: source, observer, origin

**Capture**:
One input log, as recorded by a single **Node**.
_Avoid_: trace file, source log, export

**Capture order**:
The original order of the rows in one **Capture**.
_Avoid_: line order, file order

**Backbone**:
The gNB **Capture**. Its **Capture order** decides the order of the merged log, and rows from the other **Captures** are placed around it.
_Avoid_: primary, reference capture

### Matching

**Anchor**:
A unique pair of rows from two **Captures** that record the same over-the-air or over-the-wire event, such as one PDSCH seen by both the UE and the gNB.
_Avoid_: fusion, correlation

**Counterpart**:
The other row of an **Anchor**, from the UE or core **Capture**: the row a **Merged row** stands for besides the **Backbone** row (`ue_line=`, `mme_line=`).
_Avoid_: peer (an NGAP socket), partner

**Merged row**:
The single row that stands for an **Anchor** in the merged log: the **Backbone** row, plus the data from the other **Capture** that the **Backbone** row lacks. It belongs to both **Nodes**' rows.
_Avoid_: fused event, enriched row
