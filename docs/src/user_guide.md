# User Guide

This section is meant to help get started with Tramex.

## Tramex in a nutshell

Tramex is a 4G/5G network analyzer. With Tramex, it is possible to analyze each message of a 4G (LTE) or 5G (NR) communication. Those messages are called traces. Tramex allows users to read protocol traces and display content data such as the channels followed during the communication, the RRC state, resource block allocations, and HARQ processes. Tramex was developed to be accessible from several platforms:

- **Browser mode**: the user only needs to go on the [`tramex website`](https://tramex.github.io/tramex/)
- **Binary mode**: the user needs to download the binary file of tramex from the [releases page](https://github.com/tramex/tramex/releases) and run it
- **Crates mode**: the user can download and install Tramex with the command: `cargo install tramex` and then run `tramex` in the terminal

## Get started with Tramex

The Tramex interface is always alike, no matter the mode used. In this section, the various functionalities will be described.

### Documentation access

**General information** is accessible with a click on the `Menu` button on the left of the top bar then `About`.

**Tramex repository** is also accessible from the Tramex interface with a click on the `About` button on the left of the top bar then [`Tramex repository`](https://github.com/tramex/tramex).

From the Tramex interface, it is possible to access different documentations:

- **User documentation**: Click on the `About` button on the left of the top bar then [`User documentation`](https://tramex.github.io/tramex/docs/documentation.html).
- **Tramex code documentation**: Click on the `About` button on the left of the top bar then [`tramex type`](https://tramex.github.io/tramex/crates/tramex/).
- **Tramex tools code documentation**: Click on the `About` button on the left of the top bar then [`tramex-tools types`](https://tramex.github.io/tramex/crates/tramex_tools/).

---

### Processing modes

In order to analyze frames, Tramex offers two processing modes:

- File reader: read recorded data from a `.log` file.
- Websocket: read real-time data from a server.

The user can choose the processing mode using the buttons `Choose ws or file` on the top of the left vertical panel. This panel collapses automatically once a file is loaded or a websocket is connected; use the `◀` / `▶` button on the left edge to show or hide it at any time.

#### File reader mode

When using the file reader mode, the user is asked to provide the file to read which can be done in two ways:

- With the file explorer by clicking on the `Open file...` button in the left vertical panel.
- From the files list in the left vertical panel by clicking on the arrow on the left of each directory name until reaching the desired file.

When done with the file, it is possible to close it by clicking on the `Close` button on the left vertical panel. It is necessary to close the current file to open another one or switch to the websocket mode.

#### Websocket mode

When using the websocket mode, the user is asked to provide the IP address as well as the port number of the distant server. The information must be provided in the format `ws://127.0.0.1:9001` where `127.0.0.1` is the example IP address and `9001` is the example port number in the typebar below the processing mode choosing buttons. Then click on the `Connect` button.

The connection might take a few moments and if Tramex cannot connect to the server using the websocket, an error message should appear in the `Errors` panel. From this window, it is possible to read the description of the error, copy it and [report it to the tramex repository](https://github.com/tramex/tramex/issues) if necessary.

---

## Analyze frames with Tramex

Regardless of the chosen mode, the display of the frame analysis using Tramex is always the same. The layout is made of fixed areas (navigation toolbar, Messages panel, status bar) and of floating windows called panels, each of them providing specific information.

This section will define the layout and the various panels available.

---

### Layout overview

```
┌ Menu bar: Menu | Windows | Capture info | Merge | Settings | About ┐
├ Toolbar: ◀ Previous  ▶ Next  | Event 12 / 4567 | Time 12:03:01.234 │
│                                             [ RRC ] [ NAS ] [ Radio ] │
├────────┬──────────────────────────────────────────────────────────┤
│ Source │  Messages (always visible)                               │
│        │                     + floating panels of the active group │
├────────┴──────────────────────────────────────────────────────────┤
└ Status bar: source | Loaded N / total | auto-loading | Fully loaded ┘
```

---

### Menu Bar

- **Menu**: reset the window positions, About, Quit
- **Windows**: show or hide each panel (once a source is open), see [Panel groups](#panel-groups)
- **Capture info**: metadata and cell state (once a source is open), see [Capture Info Window](#capture-info-window)
- **Merge**: merge gNB, UE and core captures, see [Merging UE, gNB and core captures](#merging-ue-gnb-and-core-captures)
- **Settings**: see [Options and Settings](#options-and-settings)
- **About**: links to the documentation and the repository

---

### Navigation Toolbar

The navigation toolbar is fixed at the top of the main area and is always visible once a source is active.

**Navigation controls:**
- **◀ Previous / ▶ Next buttons**: Navigate sequentially through events. `Next` is shown as `Start` before the first event is selected. While searching for the next event with an enabled layer, the button shows a spinner and `Searching…`; click it again to stop the search (events already loaded stay loaded).
- **Clickable index**: Click on the event index (`Event 12 / 4567`) to type an event number and jump directly to it
- **Time**: The timestamp of the current event

**WebSocket mode controls:**
- **⏸ Pause / ▶ Resume**: Control auto-loading of new events from the WebSocket connection

**Panel groups** (right side of the toolbar): the `RRC`, `NAS` and `Radio` buttons open a set of panels in one click, see [Panel groups](#panel-groups).

---

### Status Bar

The status bar at the bottom of the window shows:
- The active source (file path or websocket URL)
- **Loaded**: number of events in memory, with the total number of events in the file when known
- The auto-loading state in websocket mode (`● auto-loading` / `● paused`)
- `Fully loaded` once the whole source has been read

---

### Panel groups

The analysis panels are floating windows grouped by topic. Selecting a group with the toolbar buttons opens its panels, closes the panels of the other groups and enables the matching protocol layers:

| Group | Panels | Layers enabled |
|-------|--------|----------------|
| **RRC** | RAN Config, RRC Status, Bearer Status, Logical Channels, Chronograph | RRC |
| **NAS** | Chronograph RAN, Identity, GTPU Tunnel | RRC, NAS, NGAP, GTPU |
| **Radio** | Resource Blocks, HARQ, Chronograph MAC-RLC-PDCP, Power | PHY |

- The **RRC** group is selected automatically when a file is opened or a websocket is connected.
- The Chronograph belongs to the NAS group (it is listed there in the Windows menu) but is also opened by the RRC shortcut, as it is useful in both contexts.
- Clicking the active group closes its panels.
- To mix panels from several groups, or to show a single panel, use the **Windows** menu in the top bar: `Show all` / `Hide all` and one checkbox per panel. The menu stays open while you tick panels; click outside to close it.
- The layer selection can be refined afterwards in **Settings → Layers**.

---

### Message Panel

The Message panel is fixed in the center of the window and displays the detailed content of the currently selected trace.

**Information displayed:**
- **First line**: the **Show full message** toggle, the protocol layer (RRC, NAS, NGAP, PHY, etc.) as a colored badge, then the trace's first line without its time and layer (for example `DL 0001 01 4601  213.13 PDCCH: ss_id=2 cce_index=4 al=2 dci=1_1`). For a row of a merged log, the Node and line follow in small text.
- **Links**: one line per kind of link that applies to the trace. Each linked trace shows its layer and a condensed name (channel and `frame.slot` for PHY, the message name otherwise); hovering shows its first line, clicking goes to it. More than six links fold into a **+N** menu.
  - **⬆ carrier**: the trace carrying this one (the PHY channel of a MAC, RLC, PDCP or RRC trace, the RRC message of a NAS message...)
  - **⬇ carries**: the traces this one carries
  - **➡ schedules**: on a PDCCH, the PDSCH or PUSCH it schedules (5G only)
  - **⬅ scheduled by**: on a PDSCH or PUSCH, the PDCCH scheduling it (5G only)
  - **↪ feedback at**: on a PDSCH, the PUCCH or PUSCH carrying its HARQ ACK, with the ACK bits as squares (green for ACK, red for NACK)
  - **↩ feedback for**: on a PUCCH or PUSCH carrying ACK bits, the PDSCHs it answers

  A search still running while the capture loads shows *pending…*; a search that found nothing shows *not found*.
- **Full message** (when **Show full message** is on): the fields the merger added to a merged row, then the rest of the trace, with a button to copy the whole trace.

**HARQ feedback links:** a PDSCH sent at `frame.slot` with `k1=N` is answered `N` slots later by the uplink row that carries `ack=` bits for the same UE, cell and RNTI, logged by the same Node. The slot count of a frame comes from the capture's `dl_mu` (20 slots when the capture does not say). When two rows carry ACK bits on that slot, no link is made. One row can answer several PDSCHs; which bit answers which PDSCH is not resolved.

**Scheduling links:** a PDCCH with a DCI `0_x` schedules the PUSCH sent `k2` slots later, one with a DCI `1_x` schedules the PDSCH sent `k0` slots later, for the same cell and RNTI, logged by the same Node. `k2` is on the PDCCH; `k0` comes from the RRC messages of the capture and is 0 when they do not give it (the usual case: same slot). No link is made when several rows qualify, or when the HARQ process or `rv_idx` differ. A Msg3 shows *not found*: it is scheduled by the RAR and not by a PDCCH.

**AI Explain feature** (when enabled):
- **AI Explain button**: Sends the current trace to a configured AI provider (e.g., Mistral) for an explanation
- The AI returns a human-readable explanation of the protocol message, displayed as formatted Markdown
- Useful for understanding complex RRC, NAS, or NGAP messages without consulting external documentation

---

### Capture Info Window

The **Capture info** menu of the top bar opens a window with two tabs.

**Metadata**: what the header of the capture says about the node and its cell: technology, node, version, PCI, mode, ARFCN, number of resource blocks, numerologies, CORESET0, SSB... It is the same for the whole capture; only known fields are listed. In a merged log, it is the gNB's header.

**Cell state**: the configuration **in force at the current event**. It follows you when you navigate, backward too:

| Section | Content |
|---------|---------|
| **RRC and bearers** | RRC state, last RRC message, SRB and DRB |
| **RAN config** | SIB1, SIB2 and SIB3 fields, allowed and configured NSSAI |
| **Identity** | Addresses, DNN/APN, GUTI, TAI, AMBR, QoS rules |
| **PDCCH: cell** | Search spaces and CORESETs known for the whole cell (CORESET0 from the header, then SIB1) |
| **PDCCH: UEs** | Search spaces and CORESETs of each UE, from its RRC setup and reconfigurations. The UE of the current event is highlighted and unfolded |

*Nothing known at this point* means that no event up to the current one gave this information. For example, a UE already connected when the capture started has no PDCCH configuration, because its RRC setup was not logged.

In a merged log, the PDCCH sections use the rows of every node and name the node of each UE; the other sections only use the gNB's rows.

---

### RRC Status Panel

The RRC Status panel visualizes the Radio Resource Control (RRC) connection state machine.

**State machine visualization:**
- Displays the current RRC state: **IDLE**, **INACTIVE** (5G only), or **CONNECTED**
- Shows the direction of the current RRC message with arrows between **BASE STATION** and **USER EQUIPMENT**
- Highlights the current state with distinct colors

**State transitions:**
- **IDLE → CONNECTED**: Triggered by RRC Connection Setup Complete (LTE) or RRC Setup Complete (NR)
- **CONNECTED → IDLE**: Triggered by RRC Connection Release (LTE) or RRC Release (NR)
- **CONNECTED ↔ INACTIVE**: 5G NR specific transitions via RRC Suspend/Resume messages

**Technology awareness:**
- Automatically detects LTE or NR technology and applies the correct state transition rules
- Maintains state history for accurate state reconstruction when navigating backward through events

---

### Bearer Status Panel

The Bearer Status panel visualizes the radio bearers established between the base station and the UE, as two state machines:

- **SRB (signaling)**: **SRB1**, **SRB2** or **SRB3**, highlighted in orange
- **DRB (traffic)**: **DRB1**, **DRB2** or **DRB3**, highlighted in green

**State transitions:**

| Message | Content (`radioBearerConfig`) | New state |
|---------|-------------------------------|-----------|
| RRC setup | `srb-ToAddModList` → `srb-Identity 1` | SRB1, no DRB |
| RRC reconfiguration | `srb-ToAddModList` → `srb-Identity 2` | SRB2 |
| RRC reconfiguration | `drb-ToAddModList` → `drb-Identity 1` | DRB1 |
| RRC release | — | no SRB, no DRB |

SRB3, DRB2 and DRB3 are displayed but not triggered yet.

**Behavior:**
- The state does not change until a message updating the SRB or DRB is passed
- The arrows between **BASE STATION** and **USER EQUIPMENT** light up when the focused message changes the bearers
- Maintains state history for accurate state reconstruction when navigating backward through events

---

### Logical Channels Panel

The Logical Channels panel visualizes the mapping between logical, transport, and physical channels for the current message.

**Grid layout:**
- **Rows**: Logical channels (top), Transport channels (middle), Physical channels (bottom)
- **Columns**: Downlink (left) and Uplink (right)

**Channel highlighting:**
When an RRC message is focused, the panel highlights the channels that carried that message:

| Color | Channel Type | Description |
|-------|--------------|-------------|
| Red | Broadcast | Message intended for all UEs in the network |
| Blue | Common/Shared | Message intended for a group of UEs |
| Orange | Dedicated | Message intended for a specific UE |
| Green | Traffic | Data channel |

**Technology indicator:**
- Displays the detected technology (LTE or NR) at the top of the panel

**Hover tooltips:**
- Hover over any channel label to see a description of its type and purpose

---

### RAN Config Panel (BST Config)

The RAN Config panel displays parsed configuration fields from RRC System Information Blocks (SIBs) and NAS messages.

**Sections displayed:**

**General:**
- Technology (LTE/NR)
- PCI (Physical Cell Identity)
- Mode (FDD/TDD)
- ARFCN (Absolute Radio Frequency Channel Number)
- I/O Mode (MIMO/SISO)

**SIB1 fields** (when SIB1 message is encountered):
- MCC/MNC (Mobile Country/Network Code)
- Cell ID
- Tracking Area Code
- q-RxLevMin, q-QualMin (cell selection parameters)
- Frequency band, subcarrier spacing, carrier bandwidth (5G NR)

**SIB2/SIB3 fields** (cell reselection parameters):
- q-Hyst (hysteresis)
- s-IntraSearch, t-ReselectionNR
- Neighbor cell lists

**NSSAI section** (5G NR only):
- Displays configured and allowed S-NSSAI (Network Slice Selection Assistance Information)
- Shows SST (Slice/Service Type) with descriptions: eMBB, URLLC, mMTC, V2X
- Indicates which slices are allowed for the UE

**Behavior:**
- Fields persist until a new SIB message updates them
- Supports both 4G LTE and 5G NR message formats

---

### Identity Panel

The Identity panel displays parsed identity information from NAS messages.

**4G LTE fields** (from Attach Accept):
- **PDN Address**: PDN type, IPv4/IPv6 addresses
- **Network**: APN (Access Point Name), DNS servers
- **GUTI (MME)**: MCC, MNC, MME Group ID, MME Code, M-TMSI
- **TAI List**: Tracking Area Codes with decoded MCC/MNC

**5G NR fields** (from Registration Accept / PDU Session Establishment Accept):
- **PDU Address**: Session type, IPv4/IPv6 addresses
- **Network**: DNN (Data Network Name), DNS servers
- **5G-GUTI**: MCC, MNC, AMF Region ID, AMF Set ID, AMF Pointer, 5G-TMSI
- **TAI List**: Tracking Area Codes
- **QoS Rules**: Rule identifier, DQR, precedence, QFI
- **Session AMBR**: Downlink/Uplink maximum bit rates
- **5QI**: 5G QoS Identifier

**Behavior:**
- Automatically switches between 4G and 5G display based on detected technology
- Values persist until a new NAS message updates them

---

### Chronograph RAN Panel

The Chronograph RAN panel displays a visual timeline of message exchanges between network elements.

**Layout:**
- Three vertical lifelines: **UE** (User Equipment), **BST** (Base Station), **CN** (Core Network)
- Horizontal arrows represent messages flowing between elements
- Messages are displayed chronologically from top to bottom

**Arrow mapping:**
| Layer | Direction | Arrow |
|-------|-----------|-------|
| RRC | UL | UE → BST |
| RRC | DL | BST → UE |
| NAS | UL | UE → CN |
| NAS | DL | CN → UE |
| NGAP | TO | BST → CN |
| NGAP | FROM | CN → BST |
| GTPU | TO | BST → CN |
| GTPU | FROM | CN → BST |

In a merged log, each arrow is read from the Node that logged the row:
- `TO` and `FROM` of a core NGAP row are the core's: `TO` is CN → BST.
- RRC rows are drawn only when the UE or the gNB logged them, and GTPU rows only when the gNB did.
- NAS goes between UE and CN whichever Node logged it.
- A Merged row draws one arrow; rows of other layers (such as IMS) draw none.

The Chronograph MAC-RLC-PDCP panel follows the same rule: rows the core logged draw no arrow.

**Highlighting:**
- **Current event**: Bright blue, thicker arrow
- **Related events** (parent/child traces, e.g. a NAS message and the RRC/NGAP message carrying it): Lighter blue
- **Other events**: Theme-aware default color

**Features:**
- Auto-scrolls to center on the focused event
- Displays layer type and message name on each arrow
- When the PHY trace carrying an RRC or NAS message is found, its `frame:slot` is shown at the start of the label (e.g. `730:1 RRC - …`), same format as the HARQ panel. Logs without PHY traces keep the plain `LAYER - message` label. NGAP and GTPU never get this prefix (they are not sent over the air)
- Layer checkboxes (RRC, NAS, NGAP, GTPU) filter the displayed arrows
- Click an arrow to navigate to the corresponding trace
- Navigating back to an event older than the kept buffer rebuilds the arrows around it

---

### GTPU Tunnel Panel

The GTPU Tunnel panel displays the user-plane tunnel parsed from GTPU traces, such as:

```
13:20:45.574 [GTPU] TO 127.0.1.100:2152 G-PDU TEID=0x5315caa3 QFI=1 SDU_len=1452: IP/TCP 192.168.3.2:51158 > 172.217.18.202:443
```

**Layout:**
- Two lifelines: **BST** (Base Station) on the left and **UPF** on the right, with the GTP-U peer IP and port under the UPF label (e.g. `127.0.1.100:2152`)
- One arrow per tunnel and direction, labeled with its **TEID** (Tunnel Endpoint Identifier) and **QFI** (QoS Flow Identifier):

| Direction | Arrow |
|-----------|-------|
| UL (`TO`) | BST → UPF |
| DL (`FROM`) | UPF → BST |

**Behavior:**
- Each new TEID adds a new arrow; previous tunnels are kept, ordered by first appearance
- An existing arrow shows the QFI of the latest GTPU message on its TEID
- Focusing a GTPU trace highlights the arrow of its tunnel in blue
- Click an arrow to navigate to the latest trace of that tunnel

---

### Chronograph MAC-RLC-PDCP Panel

This panel follows the same timeline, highlighting, auto-scroll, buffer rebuild, and click-to-navigate principles as the [Chronograph RAN Panel](#chronograph-ran-panel). Its key differences are:

- Two lifelines only: **UE** and **BST**
- Displays **MAC**, **RLC**, and **PDCP** traces
- **UL** arrows flow from UE to BST; **DL** arrows flow from BST to UE
- Arrow labels contain the layer and full log message; hover an arrow to read the full message in a tooltip
- Arrow labels start with the `frame:slot` of the carrying PHY trace when it is found (e.g. `730:1 MAC - DL 003d 01 LCID:4 len=58 …`)
- Layer checkboxes (MAC, RLC, PDCP) filter the displayed arrows

**Layout:**

The window is split horizontally:
- **Left**: the message timeline (scrollable, resizable)
- **Right**: a bearer status column showing which SRB/DRB channels are used by the focused trace, styled like the [Bearer Status panel](#bearer-status-panel)

**Bearer detection:**

- **RLC / PDCP**: the bearer name is read directly from the log line (e.g. `[RLC] DL 0001 DRB1 ...` → DRB1)
- **MAC**: every `LCID:N` in the line is mapped to a channel (a MAC trace can activate several at once):

| LCID | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|------|-----|-----|-----|-----|-----|-----|-----|-----|
| Channel | NA | SRB0 | SRB1 | SRB2 | SRB3 | DRB1 | DRB2 | DRB3 |

**Highlighting:**
- Channels carried by the focused trace light up in orange (SRB) or green (DRB)
- Several channels can be highlighted simultaneously for multi-LCID MAC traces

Refer to the [Chronograph RAN Panel](#chronograph-ran-panel) for the common chronograph behavior.

---

### Resource Blocks Panel

The Resource Blocks panel visualizes the 5G NR Physical Resource Block (PRB) allocations over time.

**Grid axes:**
- **Y-axis (Frequency)**: Physical Resource Blocks (PRBs), typically 51 PRBs
- **X-axis (Time)**: Symbols (detailed) or Slots (aggregated)

**View modes:**
- **Symbol view**: 14 symbols per slot, detailed allocation visualization
- **Slot view**: Aggregated view showing highest-priority resource per PRB per slot

**Resource types and colors:**
| Type | Color | Description |
|------|-------|-------------|
| PDCCH | Dark green | Downlink control channel |
| PUCCH | Light green | Uplink control channel |
| PDSCH | Blue | Downlink data channel |
| PUSCH | Cyan | Uplink data channel |
| PRACH | Yellow | Random access channel |
| SSB | Magenta | Synchronization Signal Block |
| DMRS | Red | Demodulation Reference Signal |

**Navigation:**
- **Frame navigation**: ◀◀ / ▶▶ buttons to move by frames (10ms)
- **Subframe navigation**: ◀ / ▶ buttons to move by subframes (1ms)
- **Cell size slider**: Adjust the size of grid cells for visibility

**Features:**
- Auto-centers on focused PHY event; when a MAC, RLC, PDCP, RRC or NAS trace is focused, centers on the PHY trace carrying it
- Highlights cells belonging to the focused event (or its carrying PHY trace)
- When a PHY trace is focused, the blocks directly linked to it (its PDCCH, the data it schedules, its HARQ feedback) are outlined and keep the color of their channel. The sign of the link is shown in the header of their slot, with the same signs as the Message and HARQ panels, and hovering the block names it. A HARQ feedback is sent several slots later: in symbol view, scroll right to see it, or switch to slot view
- Displays frame range at the top
- Hover over cells for detailed PHY allocation info
- Grays out slots outside the received event range

**PDCCH:** a PDCCH line gives no PRB. Its position comes from its search space and CORESET, learned from the capture's header (search space 0), SIB1 (common search spaces) and the UE's RRC setup or reconfiguration (UE search spaces). A PDCCH whose search space is not known is not drawn. See the PDCCH sections of the [Capture Info Window](#capture-info-window) to check what is known at the current event.

---

### HARQ Panel

The HARQ panel provides a chronograph-style visualization of PHY layer events, showing the HARQ (Hybrid Automatic Repeat Request) process flow.

**Layout:**
- Two vertical lifelines: **UE** and **BST**
- Arrows colored by HARQ process (0-15), with different colors for DL and UL
- Legend shows active HARQ processes with their colors, DL on the first row and UL on the second

**Supported channels:**
| Channel | Direction | Role |
|---------|-----------|------|
| PDCCH | DL | Control channel carrying DCI grants |
| PDSCH | DL | Downlink data |
| PUSCH | UL | Uplink data |
| PUCCH | UL | Uplink control (ACK/NACK feedback) |

**Arrow labels:**
- **PDCCH**: `PDCCH dci={format} ndi={} rv_idx={}`
- **PDSCH**: `PDSCH retx={} rv_idx={}`
- **PUSCH**: `PUSCH retx={} rv_idx={} crc={OK/KO} ack={bits}`
- **PUCCH**: `PUCCH format={} ack={bits}`

The color of the arrow gives its HARQ process (see the legend). UL and DL processes are numbered apart: UL 3 and DL 3 have nothing in common, and each has its own color. A PDCCH belongs to the process of the data it schedules: UL for DCI `0_x` (PUSCH), DL for DCI `1_x` (PDSCH).

**Filtering:**
- Automatically filters out non-HARQ events (MIB/SIB broadcasts, CSI-only PUCCH)
- Click a process in the legend to show only its PDCCH and PDSCH, with the PUCCH or PUSCH acknowledging them (DL), or its PDCCH and PUSCH (UL); click it again to show everything

**Features:**
- Color-coded HARQ processes for easy tracking
- Focused event highlighted with background bar
- When a MAC, RLC, PDCP, RRC or NAS trace is focused, the PHY trace carrying it is highlighted and scrolled into view
- A highlighted row keeps the color of its HARQ process: its arrow is thicker, on a light background, and the sign of its link to the focused trace is shown on the right. The signs are the ones of the Message panel (**⬆** carrier, **➡** schedules, **⬅** scheduled by, **↪** feedback at, **↩** feedback for); hovering the row names the link
- When a PDSCH is focused, the PUCCH or PUSCH carrying its HARQ feedback is highlighted; when that row is focused, every PDSCH it answers is (see the Message panel for how they are linked)
- When a PDCCH is focused, the PDSCH or PUSCH it schedules is highlighted the same way, and the other way round. Only direct links are: a PDCCH does not highlight the ACK of its PDSCH
- Click an arrow to navigate to the corresponding trace
- Auto-scrolls to centered on focused event
- Track retransmissions via `retx` and `rv_idx` fields

**In a merged log** (see [Merging UE, gNB and core captures](#merging-ue-gnb-and-core-captures)):
- A Merged row shows the gNB's decoded feedback (`ack=`) and, when the UE logged different bits, the UE's (`ue_ack=`); the label then ends with `(mismatch)` in the error color.
- A PDSCH shows the UE's DL CRC verdict as `ue_crc=OK` or `ue_crc=KO`.
- A PUSCH's `crc=` stays the gNB's UL data CRC, apart from the feedback.
- A UE row that was not merged shows its own feedback and verdict as `ue_ack=` and `ue_crc=`.
- Rows are placed by the `hfn` the merger resolved; a UE row without one is not drawn.

---

### Power Panel

The Power panel displays four point graphs sharing a common SFN (System Frame Number) X axis, built from the measurements that the receiver of each channel logs on its PHY traces: the gNB on **PUSCH** and **PUCCH**, the UE on **PDSCH** and **PDCCH**:

| Metric | Description |
|--------|-------------|
| **EPRE** | Energy Per Resource Element (dB) |
| **SNR** | Signal-to-Noise Ratio (dB) |
| **TA** | Timing Advance (µs) |
| **CSI** | Channel State Information (decoded from binary, e.g. `0101` → 5) |

**Layout:**
- Four stacked graphs, each with its own Y axis auto-scaled to visible data
- Shared X axis labeled with frame numbers at frame boundaries
- Points only (no lines) since events do not arrive in SFN order

**Controls:**
- **Window slider**: Adjust the number of frames displayed (5–500)
- **◀◀ / ▶▶**: Navigate by one frame
- **PUSCH / PUCCH / PDSCH / PDCCH toggles**: Show or hide samples from each channel type
- **Drag**: Pan the X window left/right

**Features:**
- Focused event highlighted with an accent ring and a vertical marker across all graphs
- Hover over a point to see all measurements in a tooltip (including raw CSI bits)
- Click a point to navigate to the corresponding trace
- Window automatically re-centers on the focused event; for a MAC, RLC, PDCP, RRC or NAS trace, on the frame/slot of the PHY trace carrying it (the point is highlighted when that PHY trace has a sample)
- The X axis follows the cell's numerology (`dl_mu` in the log header).
- In a merged log each channel is plotted as its receiver measured it: the gNB's values for PUSCH and PUCCH, the UE's for PDSCH and PDCCH. A Merged downlink row is plotted with its `ue_` values (`ue_epre=`, `ue_snr=` …). Values the sending Node logged are left out, so a UE's transmit values are never shown as received power.

---

## Merging UE, gNB and core captures

Captures of one session, logged by a gNB and by a UE, a core (MME/AMF) or both, can be merged into one log that Tramex opens like any other. Only the gNB capture is required: merge it with a UE capture, a core capture, or both.

### From the application

Click **Merge** in the top bar; no source needs to be open.

1. **Choose…** the gNB capture, then the UE and/or core capture. **✖** removes a chosen capture.
2. Leave **Offset (ms)** empty to let Tramex estimate the clock offset of the UE or core capture, or type the number of milliseconds to add to its timestamps.
3. Click **Merge**. The window then shows what the merge did, or why it stopped.
4. Click **Open in Tramex** to analyze the merged log right away (it replaces the source currently open), or **Save as…** to keep it. The merged log is not saved until you do so.

In the web version, the page does not respond while it merges large captures.

### From the command line

`tramex-merge` does the same:

```sh
tramex-merge --gnb gnb.log --ue ue.log --mme mme.log
```

- `--gnb` is required. `--ue` and `--mme` are optional: leave one out to merge the gNB capture with the other only.
- The merged log is written to `merged.log` in the current directory unless `--output` names another file. The output file must not exist yet: the command never overwrites a file.
- What the merge did (rows per node, both offsets and where they came from, anchors per channel, rows left unmerged) is printed on stderr.

If it answers `missing --ue` or `missing --mme`, the installed version dates from before these captures became optional: run `cargo install --path tramex-merge --force` from the repository.

### How captures are merged

- The merged log follows the gNB capture's order. A PDSCH, PUSCH, PDCCH, PUCCH or PRACH that both the UE and the gNB logged becomes one **Merged row**, and so does an NGAP PDU that both the gNB and the core logged. Every other UE and core row stays after the merged row it follows in its own capture (PHY anchors for the UE, NGAP anchors for the core) and before the next one; between them it is placed by time.
- The UE and core clocks are put on the gNB's clock. Each offset is estimated, from shared PHY rows (UE) and shared NGAP PDUs (core), unless it is given:
  - `--ue-offset-ms N`: milliseconds to add to the UE capture's timestamps
  - `--mme-offset-ms N`: milliseconds to add to the core capture's timestamps

  Each flag needs its capture (`--ue-offset-ms` without `--ue` is refused).

The merge stops and writes nothing when:
- the gNB capture's header does not give its cell (PCI, ARFCN and numerology, from a `# Cell` or `# Metadata:` line);
- the cell uses a numerology other than 0 or 1;
- the UE capture's header gives a different cell;
- a clock offset cannot be trusted and was not given (`UE↔gNB: no reliable clock offset (…); set it with --ue-offset-ms`);
- a line of a capture is not part of a timestamped row.

### Reading a merged log

Open a saved merged log with **Open file...**. Each row of a merged log belongs to the Node that logged it, and the Message panel shows it (for example `GNB · line 1113 + UE · line 7209` for a Merged row). Association runs in each Node's own capture order, so a merged log gives the same parent links as each capture opened on its own. HARQ feedback and scheduling links stay within a Node. The radio panels read the merged fields: see the HARQ, Power and Chronograph sections. The log format is described in [Log File Format](./amarisoft-resources/log_file_format.md#tramex-merged-log).

---

## Options and Settings

All options are grouped in the **Settings** window, opened from the **Settings** menu in the top bar. The window has four tabs: **AI**, **Layers**, **File options** and **Parameters**.

### Layer Filtering

The **Layers** tab allows filtering which protocol layers are displayed. Selecting a panel group in the toolbar applies a preset (see [Panel groups](#panel-groups)); this tab lets you adjust it.

**Radio layers:**
- PHY (Physical)
- MAC (Medium Access Control)
- RLC (Radio Link Control)
- PDCP (Packet Data Convergence Protocol)
- SDAP (Service Data Adaptation Protocol) - 5G only
- RRC (Radio Resource Control)
- NAS (Non-Access Stratum)

**Core Network layers:**
- S72, S1AP (4G LTE)
- NGAP (5G NR)
- GTPU (User plane tunneling)
- X2AP, XnAP (inter-eNB/gNB interfaces)
- M2AP, LPPa, NRPPa (positioning)
- TRX (transceiver)

Toggle checkboxes to enable/disable display of specific layers. In file mode, disabled layers are skipped when navigating with `Previous` / `Next`; in websocket mode, only the enabled layers are requested from the server.

---

### File options

The **File options** tab (file mode only) sets the URL of the index of files used to populate the files list in the left panel, with a `Reload list` button.

---

### Parameters

The **Parameters** tab exposes runtime values that used to be hard-coded constants. All values are saved between sessions, and `Reset to defaults` restores them.

| Parameter | Default | Effect |
|-----------|---------|--------|
| HARQ max arrows | 100 | Arrows kept in the HARQ panel buffer |
| Chronograph RAN max arrows | 100 | Arrows kept in the Chronograph RAN panel buffer; dropped arrows are rebuilt around the focused event when navigating back |
| Chronograph MAC max arrows | 100 | Arrows kept in the Chronograph MAC-RLC-PDCP panel buffer; dropped arrows are rebuilt around the focused event when navigating back |
| File batch size | 100 | Events parsed per batch when loading a file |
| WebSocket max request size | 1024 | Max events per `log_get` request (64–4096) |
| WebSocket history | 12 h | How far back the server is asked for logs — applies to the next request |
| NAS/RRC and NGAP/NAS window | 24 traces | Traces searched in each direction to link NAS with its RRC/NGAP message — applies to newly computed relations |
| PHY relation window | 50 ms | Longest time between a MAC/RLC/PDCP/RRC/NAS message and the PDSCH/PUSCH carrying it (1–1000 ms). A longer window can link messages to the wrong PDSCH/PUSCH — applies to newly computed relations |

---

### AI Settings

The **AI** tab configures the AI-powered trace explanation feature.

**Configuration options:**
- **Provider**: Select AI provider (e.g., Mistral)
- **Model**: Select specific model (e.g., mistral-medium-latest)
- **API Key**: Enter your API key directly or load from environment variable
- **Environment variable**: Configure the variable name (default: `TRAMEX_AI_API_KEY`)

**Usage:**
1. Set `TRAMEX_AI_API_KEY` environment variable before running Tramex, or enter the key in settings
2. Navigate to any trace in the Message panel
3. Click "AI Explain" to get a human-readable explanation

**Security:**
- API keys are not saved to disk (must be re-entered or loaded from environment each session)

---

## Navigation Tips

### Proceed through the frames

To browse through the frames, use the **Previous** and **Next** buttons in the navigation toolbar.

**Jump to specific event:**
- Click on the event index number in the navigation toolbar
- Enter the desired event number
- Press Enter to jump directly to that event

### Panel management

- Use the **RRC** / **NAS** / **Radio** buttons in the toolbar to switch between panel groups
- Click on **Windows** in the top menu to show/hide individual panels
- Panels can be resized and repositioned; `Menu → Organize windows` resets their positions
- Open panels are saved between sessions
- The light/dark theme switch is on the left of the top bar
