# Amarisoft File Log Format

From the amarisoft documentation: <https://https://tech-academy.amarisoft.com/>

## LTE Software eNodeB and NR Software gNB

### PHY

#### Format

time layer dir ue_id cell rnti frame.subframe channel:short_content
        long_content

#### Doc

time
Time using the selected format.

layer
Layer ([PHY] here).

dir
UL (uplink) or DL (downlink).

ue_id
eNodeB UE identifier (hexadecimal, unique among all cells).

cell
Low 8 bits of the cell identifier (hexadecimal).

rnti
Associated RNTI (hexadecimal) or - if none.

frame.subframe
Frame number (0-1023) and either subframe number (0-9) for LTE and NB-IoT cells or slot number for NR cells.

channel
PHY channel name (e.g. PUSCH, PUCCH, PRACH, SRS, PSS, PBCH, PCFICH, PDSCH, PHICH, PDCCH, EPDCCH, ...).

short_content
Single line content.

long_content
Hexadecimal dump of the message if phy.max_size > 0.

### RLC PDCP NAS

#### Format

When a message is dumped, the format is:

time layer - ue_id message

When a PDU is dumped (debug level), the format is:

time layer dir ue_id short_content
        long_content
#### Doc
time
Time using the selected format

layer
Layer ([RLC], [PDCP], or [NAS] here).

dir
UL (uplink) or DL (downlink).

ue_id
eNodeB UE identifier (hexadecimal, unique among all cells).

short_content
Single line content.

RLC, PDCP: preceded by the SRB or DRB identifier.
long_content
NAS: full content of the NAS message if layer.max_size > 0.

### MAC RRC

#### Format
When a message is dumped, the format is:

time layer - ue_id message
When a PDU is dumped (debug level), the format is:

time layer dir ue_id short_content
        long_content
#### Doc

time
Time using the selected format

layer
Layer ([MAC] or [RRC] here).

dir
UL (uplink) or DL (downlink).

ue_id
eNodeB UE identifier (hexadecimal, unique among all cells).

cell_id
Primary cell identifier. See cell_id

short_content
Single line content.

long_content
MAC: hexadecimal dump of the message if layer.max_size > 0.
RRC: full ASN.1 content of the RRC message if layer.max_size > 0.
long_content
MAC, RLC, PDCP: hexadecimal dump of the message if layer.max_size > 0.
RRC: full ASN.1 content of the RRC message if layer.max_size > 0.



### S1AP NGAP X2AP XnAP M2AP GTP-U

#### Format
When a message is dumped, the format is:

time layer - message
When a PDU is dumped (debug level), the format is:

time layer dir ip_address short_content
        long_content

#### Doc
time
Time using the selected format.

layer
Layer (e.g. [S1AP]).

dir
Direction: TO or FROM.

ip_address
Source or destination IP address, depending on the dir field.

short_content
Single line content.

long_content
S1AP, NGAP, X2AP, XnAP, M2AP: full ASN.1 content of the message if layer.max_size > 0.
GTPU: hexadecimal dump of the message if layer.max_size > 0.



## LTE and NR Core Network

### NAS
#### Format
When a NAS message is dumped, the format is:

time layer - message
When a NAS data PDU is dumped (debug level), the format is:

time layer dir MME_UE_ID message_type
        long_content
#### Doc
time
Time using the selected format

layer
Indicate the layer ([NAS] here).

dir
UL (uplink) or DL (downlink).

MME_UE_ID
MME S1AP UE identifier (hexadecimal).

message_type
NAS message type.

long_content
Full content of the NAS message if nas.max_size > 0.

### IP
#### Format
When a IP data PDU is dumped (debug level), the format is:

time layer dir short_content
        long_content

#### Doc
time
Time using the selected format

layer
Indicate the layer ([IP] here).

dir
UL (uplink) or DL (downlink).

short_content
Single line content (at least the IP protocol and the source and destination address).

long_content
Optional hexadecimal dump of the PDU if ip.max_size > 0.

### S1AP NGAP SBcAP LCSAP GTP-U 

#### Format
When a message is dumped, the format is:

time layer - message
When a data PDU is dumped (debug level), the format is:

time layer dir ip_address short_content
        long_content

#### Doc
time
Time using the selected format.

layer
Indicate the layer ([S1AP], [NGAP], [SBCAP], [LCSAP], or [GTPU] here).

dir
Direction: TO or FROM.

ip_address
source or destination IP address, depending on the dir field.

short_content
Single line content.

long_content
S1AP, NGAP, SBCAP, LCSAP: full ASN.1 content of the message if layer.max_size > 0.
GTPU: hexadecimal dump of the message if layer.max_size > 0.


## LTE IMS Server

### IMS SIP
#### Format
time layer dir id message
#### Doc
time
Time using the selected format.

layer
Indicate the layer.

dir
FROM or TO or - (No direction associated).

id
For IMS, represents a unique ID associated with a UE binding.
For SIP, represents a unique ID associated to a SIP dialog.

message
Log message.

### CX RX
#### Format
time layer dir addr message

#### Doc
time
Time using the selected format.

layer
Indicate the layer.

dir
FROM or TO or - (No direction associated).

addr
Source IP address for incoming messages.
Destination IP address for outgoing messages.
message
Log message.

### MEDIA
#### Format
time layer id dir protocol/media message

#### Doc
time
Time using the selected format.

layer
Indicate the layer.

dir
FROM or TO or - (No direction associated).

id
SIP associated dialog id.

protocol
Can be either RTP or RTCP.

media
Media type: audio, video or text.

message
Log message.


## Tramex enriched merged-log format

An enriched merged log is a deterministic offline artifact produced by `tramex-merge`. The first line is exactly:

```text
# TRAMEX-ENRICHED 1
```

The header may contain safe `# Cell` and `# SSB` comments reconstructed from validated numeric metadata. Exactly one `# Tramex-Inputs:` line carries a JSON manifest with the three input basenames, the applied additive clock offsets, and the event count. The final non-empty line is `# TRAMEX-END`.

Each event is stored as a structured prefix, the separator ` | `, and then the unchanged original header and payload lines:

```text
GNB id=12 t_ms=1042 line=734 ue_line=518 hfn=3 parents=9 ue_crc=OK | 12:00:01.042 [PHY] DL ...
```

Empty optional lists are omitted in real output. A compact valid example is:

```text
# TRAMEX-ENRICHED 1
# Cell 0x01: nr_arfcn=630328 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1
# Tramex-Inputs: {"ue":"ue.log","gnb":"gnb.log","mme":"mme.log","ue_offset_ms":0,"mme_offset_ms":0,"event_count":2}
GNB id=1 t_ms=0 line=10 ue_line=20 parents=2 | 00:00:00.000 [MAC] DL 019f 01 example
GNB id=2 t_ms=1 line=11 ue_line=21 hfn=0 ue_crc=OK | 00:00:00.001 [PHY] DL 019f 01 479f 0.0 PDSCH: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len=10 mod=2 rv_idx=0 cr=0.5 retx=0
# TRAMEX-END
```

The event prefix starts with the observer (`UE`, `GNB`, or `MME`) and these validated fields:

- `id`: unique event identifier used by saved relations.
- `t_ms`: elapsed time on the merged timeline; it does not alter the original direction or timestamp.
- `line`: one-based line number in that observer's original export.
- `ue_line` / `mme_line`: optional counterpart line numbers for a proven observation.
- `hfn`: optional capture-relative SFN epoch used to distinguish repeated frame numbers after wrap.
- `parents`: event IDs of validated carrier or containment parents.
- `feedback_for`: PDSCH event IDs targeted by this UL feedback occasion. The link identifies the feedback timing target and does not assert successful decoding or one particular bit value.
- `ambiguous=1`: potentially matching evidence existed but was not unique enough to collapse.
- `ue_crc`: UE receiver verdict copied onto a proven DL PDSCH pair.
- `ue_harq_tx`: raw UE HARQ bits copied onto a proven UL feedback row.
- `gnb_addr` / `mme_self_addr`: endpoint facts only when explicitly present in validated NGAP evidence.

Raw payload lines remain indented as in the original export. One exception in visual shape is Amarisoft `[PROD]` output: its root JSON braces may be bare `{` and `}` at column zero, and those braces are still part of the event's unchanged raw block rather than separate events.

Saved containment parent identifiers form a validated acyclic graph before the file is accepted. Feedback links are stored separately: they identify their timing target without asserting successful decoding. The decoder checks the marker, manifest, event count, footer, relation targets, direction compatibility, and raw archive structure in one load. The unchanged original header and raw payload after ` | ` are byte-preserved. Cross-source collapse is not a generic byte-equality claim for every layer: MAC, RLC, PDCP, RRC, and NAS rows require exact validated payload bytes together with direction, identity, scope, and a uniquely proven carrier or container; PHY linkage uses exact radio fields; NGAP uses complete ASN.1 body and validated wire evidence. NGAP clock anchors are not filters, so unmatched events remain in the artifact. The format does not duplicate original payload bytes in metadata, invent endpoints, or drop singleton events merely because no cross-source match was found.
