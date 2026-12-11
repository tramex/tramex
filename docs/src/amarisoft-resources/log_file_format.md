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

## Tramex merged log

`tramex-merge` writes one log from a UE, a gNB and a core capture (see the [User Guide](../user_guide.md#merging-ue-gnb-and-core-captures)). It is an Amarisoft log whose row headers carry a prefix.

### Header

```
# TRAMEX-MERGED 1
# Tramex-Inputs: {"ue":"ue.log","gnb":"gnb.log","mme":"mme.log","ue_offset_ms":-1,"mme_offset_ms":0}
# lteenb version 2026-06-12
# Cell 1: NR TDD band=n78 …
# SSB: …
```

- The first line, the **marker**, is exactly `# TRAMEX-MERGED 1`. Tramex reads a file as a merged log only when it starts with it.
- `# Tramex-Inputs:` gives the file names of the captures and the clock offsets, in milliseconds, added to the UE and core timestamps. A UE or core capture that was not given has `null` for its name and offset.
- Then come the gNB capture's radio comments (version, `# Cell`, `# SSB:`), which give the cell to the radio panels.

### Rows

Each row is its original header with a prefix, then its original continuation lines, byte for byte:

```
UE line=39 hfn=0 | 10:34:51.026 [PHY] DL 0001 00 ffff   176.0 PDSCH: harq=si prb=3:7 …
GNB line=1113 ue_line=7209 hfn=0 ue_crc=OK ue_snr=32.5 | 10:34:51.342 [PHY] DL 019f 01 479f   208.1 PDSCH: harq=6 …
GNB line=23519 mme_line=1952 | 10:34:57.030 [NGAP] TO 01de 01a0 127.0.1.100:38412 Uplink NAS transport
MME line=52 | 10:34:51.075 [NAS] UL 01dd 5GMM: Registration request
```

Prefix grammar:

```
row      = node " line=" N [ " " counterpart "=" N ] { " " key "=" value } " | " header
node     = "GNB" | "UE" | "MME"
counterpart = "ue_line" | "mme_line"
```

- `node` is the **Node** that logged the row, and `line=` is the row's header line in that Node's capture (from 1). Timestamps keep their original text; the clock offsets only decide where the row is placed.
- A **Merged row** stands for one event both Nodes logged: it is the gNB row, with `ue_line=` or `mme_line=` naming the other Node's row.
- `hfn=` is the hyper-frame number (SFN epoch) of a PHY row, counted from the first gNB PHY row (from the first UE PHY row when the gNB logged none). A UE PHY row whose position could not be resolved has none.
- `ue_<key>=` and `mme_<key>=` are the other Node's header fields that the gNB header lacks or reports differently, such as `ue_crc=` on a PDSCH. Equal fields are left out, and a key the other Node repeats is never added.
- Keys are unique within a prefix, and values contain no space and no ` | `.

### Node and sender

The Node is who logged a row, not who sent the message. A gNB `[NGAP] TO` row is a PDU the gNB sent; a core `[NGAP] TO` row is one the core sent, so the same PDU appears as `TO` in one capture and `FROM` in the other. Likewise the UE logs a PUCCH it sent and the gNB logs the one it received. Tramex reads directions from the side of the row's Node.

### Compatibility

- Tramex versions without merged-log support cannot read this file: the prefix hides the timestamp at the start of each row.
- A merged log is not an Amarisoft log any more; Amarisoft tools do not read it.
- Removing each row's prefix up to and including ` | ` gives back the original rows, but rows of the three captures are interleaved.
