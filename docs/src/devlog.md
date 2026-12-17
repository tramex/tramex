# **Development Log**

## Overview
This document tracks major improvements to Tramex, including the indexed file navigation system, automatic batch continuation, and the fixed layout with a navigation toolbar and grouped panels.

---

### 1. Indexed Pre-Scan with Lazy Parsing

##### Implementation Date
2025-10-10

### 1.0. Overview
#### 1.0.1 Problem Solved
- Slow navigation through large log files (900k+ events)
- Landing on filtered/disabled layers when navigating
- No visibility into total event count or progress

#### 1.0.1 Solution: File Index System
Implemented a lightweight index that pre-scans the file to identify all log boundaries and extract metadata without full parsing.

#### 1.0.2. Performance Improvements
- **Index building**: ~3-4x faster (8s → 2-3s for 900k traces)
- **Navigation**: Instant jumps to any event position
- **Memory**: Only parsed events are cached
- **Filtering**: Can skip disabled layers efficiently

### 1.1. Key Components

**File Index (`file_index.rs`)**
- Scans file on load to identify all log boundaries
- Extracts metadata (timestamp and layer) for each log
- Stores line ranges for efficient random access
- Provides search methods for finding enabled logs
- Enables instant total count and progress tracking

**Enhanced InterfaceTrait**
Extended with new methods:
- `supports_preloading()` - File: true, WebSocket: false
- `get_total_event_count()` - File: Some(count), WebSocket: None
- `is_fully_read()` - Check if all data is loaded

**Updated File Handler**
- FileIndex field - built on first data request
- Parse cache - HashMap for caching parsed logs
- Automatic indexing when file is opened
- Lazy parsing - only parse events when accessed

**WebSocket Compatibility**
Implemented trait methods without changing core logic:
- Server still handles parsing and filtering
- No preloading support (server controls data)
- Unknown total count (returns None)

### 1.2. `tramex-tools` Architecture

The `tramex-tools` crate provides the data acquisition and parsing layer used by Tramex. Its main entry point is `Connector`, which reads traces from supported sources and returns `Data`.

#### 1.2.1. Data Model

`Data` contains a vector of `Trace` values and the index of the current trace. Each `Trace` combines:

- `MessageType`: metadata such as the protocol layer, direction, and channel.
- `Hexa`: the hexadecimal representation of ASN.1 binary data, which can be decoded according to the message type.

#### 1.2.2. Interfaces

Tramex retrieves 4G traces from an Amarisoft software core through two interfaces:

- `File`, which reads multiple traces from a log file.
- `WsConnection`, which requests traces through the WebSocket API.

`Connector` exposes constructors for these sources and two principal data-loading methods:

- `get_more_data` requests more traces. For WebSocket sources, it sends a message to the server; for file sources, it reads the next unread part of the file and stores the resulting data.
- `try_recv` reads the WebSocket receive buffer and is typically called whenever the UI refreshes.

When a WebSocket connection is open, server messages enter a receive buffer. The application can either poll this buffer or use a callback to wake the UI when a message arrives.

#### 1.2.3. Parsing

Both interfaces serialize their input into the common trace model. File parsing starts in `file_handler`, with the indexed pre-scan and lazy parsing described above allowing traces to be located before their full payload is decoded.

#### 1.2.4. State Tracking (`CellState`)

On top of the parsed traces, `tramex-tools` provides `CellState` (`interface/cell_state/`): the configuration of the cell and its UEs, updated trace by trace in order and split in sections (`pdcch`, `rrc`, `bearers`, `identity`, `ran_config`). Each section owns its parsing and state machine; every section also keeps a `History<T>` by trace index, so the state at any loaded trace can be read back. It uses the existing `Trace::parse_asn1_to_json()` for RRC messages and the file metadata (`FileMetadata`: PCI, `dl_mu`, `ssb_mu`, `coreset0_prb`, `coreset0_idx`) as the cell-wide input. The integration with the event system is described in section 6.10, and the PDCCH section in section 8.1.5.

### 1.3. Files Modified
**New Files:**
- `tramex-tools/src/interface/interface_file/file_index.rs`
- `tramex-tools/src/interface/cell_state/` and `tramex-tools/src/interface/coreset.rs` (2026-12-09, see 1.2.4)

**Modified Files:**
- `tramex-tools/src/interface/interface_types.rs`
- `tramex-tools/src/interface/interface_file/file_handler.rs`
- `tramex-tools/src/interface/interface_file/mod.rs`
- `tramex-tools/src/interface/websocket/ws_connection.rs`
- `tramex/src/handlers/mod.rs`
- `tramex/src/handlers/handler_file.rs`

---

## 2. Automatic Batch Continuation

#### Implementation Date
2025-10-10

### 2.0. Overview
#### 2.0.1. Problem Solved
When navigating with layer filters enabled, the "Next" button would sometimes stop after loading 5-6 batches without finding an enabled layer, requiring multiple clicks to continue.

#### 2.0.2. Solution: Loop-Based Batch Loading
Modified the frontend to keep loading batches in a loop until an enabled layer is found or the end of file is reached.

#### 2.0.3. Benefits
- **No more manual clicking**: One click finds the next enabled event
- **Faster navigation**: Automatic batch loading feels instant
- **Better UX**: Users don't need to understand batching

### 2.1. Architecture
1. User clicks "Next"
2. Search through currently loaded events
3. If no enabled layer found → load next batch
4. Search through new batch
5. If still not found → load another batch
6. **Repeat until**: enabled layer found OR end of file OR error

#### 2.1.1. Implementation Details
**In `frontend.rs`:**
```rust
while self.trame_manager.should_get_more_log {
    // Load batch
    // Continue navigation
    // Loop continues if more batches needed
}
```

**In `trame_manager.rs`:**
- Sets `should_get_more_log = true` when reaching end of loaded events
- Sets `continue_navigation_after_load = true` to resume search
- Automatically continues until enabled layer found

### 2.2. Files Modified
- `tramex/src/frontend.rs` - Added while loop for batch continuation
- `tramex/src/panels/trame_manager.rs` - Navigation logic with flags

---

## 3. Fixed Layout, Navigation Toolbar & Panel Groups

#### Implementation Date
2025-10-10 : Dedicated Navigation Panel window (Previous/Next, event counter, jump to event)
2026-10-13 : Fixed layout (navigation toolbar, inline Messages, status bar), panel groups with layer presets, Settings window, unified theme
2026-11-05 : Settings → Parameters tab (HARQ max arrows, Chronograph RAN/MAC max arrows, file batch size, WebSocket request size and history window)
2026-11-09 : Incremental next-event search with loading indicator on the Next button
2026-12-15 : **Merge** (section 15.5) and **Capture info** (section 3.6) in the menu bar

### 3.0. Overview
#### 3.0.1. Problem Solved
- Every panel was a floating window: with ten of them open at once the workspace quickly became unusable
- Navigation and Messages are needed in every context, yet they could be closed or hidden behind other windows
- Hard-coded colors made the light theme partially unreadable and the look inconsistent
- Layer filters and file options took permanent space in the sidebar

#### 3.0.2. Solution: Fixed Core UI + Grouped Floating Panels
Navigation and Messages are now fixed parts of the layout. The remaining panels stay floating windows but are organized in three groups that can be switched with a single click, each group also applying a layer-filter preset.

```
┌ Menu bar: [theme] Menu | Windows | Capture info | Merge | Settings | About ───┐
├ Toolbar: [◀ Previous] [▶ Next] [⏸ Pause] | Event 12 / 4567 | Time 12:03:01.234 │
│                                                        [ RRC ] [ NAS ] [ Radio ] │
├────────┬─────────────────────────────────────────────────────────────────────────┤
│ Source │  Messages (fixed)                                                       │
│ (side  │   [RRC]  AdditionalInfos(...)                                           │
│  bar)  │   [x] Show full message        📋                                       │
│        │   [AI Explain]                                                          │
│        │                       (floating panels of the active group on top)     │
├────────┴─────────────────────────────────────────────────────────────────────────┤
└ Status: File: trace.log | Loaded 1500 / 4567 | ● auto-loading     Fully loaded ─┘
```

#### 3.0.3. Future Enhancements
1. **Keyboard shortcuts**: Arrow keys for Previous/Next
2. **Event markers / bookmarks**: Mark and save important event positions
3. **Search**: Search through events by content
4. **Dockable panels**: Optional `egui_tiles`/`egui_dock` layout for split views inside a group
5. **Batch controls**: Skip forward/backward by N events
6. **Auto-play**: Automatically advance through events

### 3.1. Navigation Toolbar (`navigation_panel.rs`)

`NavigationPanel::show_toolbar(ui, &NavState)` renders a single row inside a fixed `egui::Panel::top("nav_toolbar")`:

- **◀ Previous** (default style, disabled on the first event)
- **▶ Start / ▶ Next** (accent fill; disabled only when at the end *and* the source is fully loaded)
- **⏸ Pause / ▶ Resume** (WebSocket only) toggles auto-loading
- **Event N / M**: the index is a clickable label that turns into an inline text field to jump to a given event
- **Time**: timestamp of the current event (HH:MM:SS.FFF)

The *Layer* label was removed (the layer is shown in the Messages header) and the *Loaded* counter moved to the status bar.

The toolbar does not touch the `Application` directly: it sets flags (`should_go_next`, `should_go_previous`, `should_goto_event`, `should_toggle_auto_loading`) that `FrontEnd::ui` consumes after rendering, exactly as the former window did.

### 3.2. Panel Groups (`event_bus.rs`, `frontend.rs`)

`EventSubscriber` gained two methods:

```rust
pub enum PanelGroup { Main, Rrc, Nas, Radio }

pub trait EventSubscriber: Send {
    fn group(&self) -> PanelGroup;                       // required
    fn show_inline(&mut self, _ui: &mut egui::Ui) {}     // Main-group panels only
    fn show_window(&mut self, ctx: &egui::Context, open: &mut bool) -> Result<(), TramexError>;
    // ...event callbacks unchanged
}
```

| Group | Panels | Layer preset |
|-------|--------|--------------|
| Main | Messages (rendered inline in the central panel via `show_inline`) | — |
| RRC | RAN Config, RRC Status, Bearer Status, Logical Channels (+ Chronograph RAN) | RRC |
| NAS | Chronograph RAN, Identity, GTPU Tunnel | RRC, NAS, NGAP, GTPU |
| Radio | Resource Blocks, HARQ, Chronograph MAC-RLC-PDCP, Power | PHY |

- A panel declares a single `group()`, used for the Windows menu listing. The set of windows actually toggled by a group button is computed by `FrontEnd::windows_for_group`, which adds a few cross-group panels: the RRC shortcut also opens Chronograph RAN, which stays declared as a NAS panel.
- `EventBus::show_windows` skips `Main` panels; `EventBus::show_main` renders them inline. The event notifications are unchanged: every panel keeps receiving events whether or not its window is open.
- The group buttons on the right of the toolbar are **exclusive**: selecting a group opens its windows, closes the other groups' windows and applies its layer preset (`FrontEnd::select_group` / `layers_for_group`). Clicking the active group closes its windows.
- **RRC is the default group**: it is selected as soon as a file is loaded or a WebSocket connects, before the first data request so the server receives the RRC-only filter.
- The **Windows** menu stays non-exclusive (Show all / Hide all + one checkbox per panel, listed by group) and stays open while clicking (`MenuConfig::close_behavior(CloseOnClickOutside)`).
- `open_windows` starts empty on first launch; later launches restore the persisted state.

### 3.3. Messages, Sidebar, Status Bar and Settings

- **Messages** (`panel_message.rs`): rendered inline inside one outer `ScrollArea`; the "Layer : X" heading became a colored pill badge followed by the additional infos. "Show full message", copy to clipboard and the AI Explain section are unchanged (the inner scroll areas were removed since the whole view scrolls).
- **Sidebar** (`ui_connector`): reduced to the source selection (File / WebSocket) and the connector UI. It collapses automatically when a source becomes active and reopens when the file is closed or the socket disconnected; the ◀/▶ toggle still works in between.
- **Status bar** (`egui::Panel::bottom("status_bar")`): data source description, `Loaded N / total`, WebSocket auto-loading state, and `Fully loaded` on the right.
- **Settings window** (`app.rs`): always available from the *Settings* menu with tabs **AI** (feature `ai`), **Layers** (`FrontEnd::show_layer_options`) and **File options** (`FrontEnd::show_file_options`, File mode only).

### 3.4. Theme (`theme.rs`)

`ThemeColors` is now the single source of truth for colors and drives egui's own styling through `ThemeColors::apply_style(ctx)`, called once in `TramexApp::new`:

- One palette per mode (dark / light), with new `accent_fill` / `on_accent` fields for primary buttons
- `Visuals` per theme (`ctx.set_visuals_of`): panel/window fills, strokes, corner radii, shadows, selection and hyperlink colors, widget states
- Shared `Style` (`ctx.all_styles_mut`): compact spacing (item spacing 6×4, button padding 8×3, interact height 20) and text styles (Heading 15, Body 13, Button 13, Monospace 12, Small 10.5)
- UI colors that used to be hard-coded (navigation buttons, status labels, error labels, `color_label`) now come from the palette. Data-encoding palettes (HARQ processes, resource types, channel/arrow colors) are intentionally kept fixed.

**Gotcha:** egui's `strong_text_color()` resolves to `widgets.active.fg_stroke.color`; it must stay a text color (not the on-accent white) or every `.strong()` label becomes invisible in light mode.

### 3.5. Files Modified
**Modified Files:**
- `tramex/src/panels/navigation_panel.rs` - `show_nav` window replaced by `show_toolbar`
- `tramex/src/event_system/event_bus.rs` - `PanelGroup`, `group()`, `show_inline()`, `show_main()`, `subscriber_groups()`
- `tramex/src/event_system/application.rs` - `panel_groups()`, `show_main_panel()`
- `tramex/src/frontend.rs` - Toolbar, status bar, group toggles, `select_group`, `layers_for_group`, sidebar auto-hide, Windows menu
- `tramex/src/app.rs` - Settings window with tabs, `apply_style` call
- `tramex/src/theme.rs` - Palettes, `apply_style`
- `tramex/src/panels/panel_message.rs` - Inline rendering, layer badge
- `tramex/src/panels/*.rs` - `group()` implementations
- `tramex/src/handlers/handler_file.rs` - `ui_options` without collapsing header
- `tramex/src/parameters.rs` - runtime `Parameters` struct, Settings tab UI

### 3.6. Capture Info Window (`state_window.rs`)

Implementation : 2026-12-15

The **Capture info** menu (shown once a source is open) opens one window with two tabs:

- **Metadata**: the known fields of `Application::metadata()` (`FileMetadata`). They describe the whole source and do not depend on the focused trace. In a merged log they are the gNB Capture's.
- **Cell state**: the `CellState` **in force at the focused trace**, section by section: RRC state and bearers, RAN config, identity, cell-wide PDCCH configuration, and PDCCH configuration of each UE. The UE of the focused trace is highlighted and unfolded.

The window is not an `EventSubscriber`: it caches nothing and reads `Application::cell_state()` at `current_index()` on every frame, through the histories of section 6.10. `StateWindow` belongs to `FrontEnd`. Each section is turned into `(label, value)` rows by a pure function (`metadata_rows`, `pdcch_rows`...), which is what the tests check.

---

## 4. RRC Field Viewer & Message Panel Improvements

#### Implementation Date
2025-10-10

### 4.0. Overview
#### 4.0.1. Problem Solved
- No dedicated panel for viewing specific RRC message fields
- Message panel displayed too much information (timestamp, hex always visible)
- Array values in JSON were not properly displayed
- Technology information was not visible in logical channels panel
- Technology detection relied only on file headers (which could be missing)

#### 4.0.2. Solution: RRC Field Viewer + UI Enhancements

#### 4.0.3. Benefits

**For Users:**
- Quick access to important RRC message fields
- Cleaner message panel with less clutter
- Technology always visible and correctly detected
- Easy to understand array values

**For Developers:**
- Easy to add new message configurations
- Flexible JSON path system
- Centralized technology detection
- Extensible field mapping system

#### 4.0.4. Future Enhancements

1. **Dynamic field configuration**: Load field mappings from config file
2. **More message types**: Add configurations for other RRC messages (SIB2, MIB, etc.)
3. **Field filtering**: Show/hide specific fields
4. **Export fields**: Copy field values to clipboard
5. **Field history**: Track field value changes over time
6. **Comparison view**: Compare fields across multiple messages

### 4.1. New RRC Field Viewer Panel (`bst_config.rs`)
A dedicated panel for displaying extracted fields from RRC messages with configurable field mappings.

**Key Features:**
- **Configurable field mappings**: Define which fields to extract per message type
- **JSON path navigation**: Support for nested objects and array indexing with `[N]` syntax
- **Automatic value formatting**: 
  - Arrays displayed as `[item1, item2, ...]`
  - Objects with `decimal`/`hex` fields automatically formatted
  - Units can be added to values (e.g., "dB")
- **Grid layout**: Clean table display with field names and values

**Default Configurations:**
- **SIB1 (4G)**: mcc, mnc (from `plmn-IdentityList[0].plmn-Identity`)
- **SIB1 (5G)**: q-RxLevMin, q-QualMin, mcc, mnc, cellId, trackingAreaCode (from `plmn-IdentityInfoList[0]`)

**JSON Path Examples:**
```rust
// Simple field
"message.c1.systemInformationBlockType1.cellSelectionInfo.q-RxLevMin"

// Array indexing
"message.c1.systemInformationBlockType1.cellAccessRelatedInfo.plmn-IdentityList[0].plmn-Identity.mcc"

// Nested arrays
"message.c1.systemInformationBlockType1.cellAccessRelatedInfo.plmn-IdentityInfoList[0].plmn-IdentityList[0].mcc"
```

**Value Extraction:**
- **Arrays**: `[0, 0, 1]` → displayed as `[0, 0, 1]`
- **Objects with decimal**: `{"decimal": 101, "hex": "000065"}` → displayed as `101`
- **Objects with hex**: `{"hex": "001234501"}` → displayed as `0x001234501`

### 4.2. Message Panel Improvements
**UI Cleanup:**
- **Layer type**: Now displayed as large heading
- **Timestamp removed**: No longer displayed by default
- **Hex moved**: Only shown in "Show full message" section for RRC layers
- **Simplified layout**: Less clutter, more focus on important info

**Before:**
```
RRC at 12:34:56.789
AdditionalInfos(...)
Hex: [0x12, 0x34, ...]
[Show full message checkbox]
```

**After:**
```
Layer: RRC

AdditionalInfos(...)
[Show full message checkbox]

[When checked:]
  Hex: [0x12, 0x34, ...]
  [ASN.1 text...]
```

#### 4.2.1. Condensed header and links (2026-12-11)

The panel was redesigned around the links between traces (section 7):

- **First line**: the *Show full message* toggle, the layer pill, then the trace's first line without its time and layer. A row of a merged log also shows its Node and original line.
- **One line per kind of link** (`LinkKind`, in `panels/link_kind.rs` and shared with the HARQ panel: `Carrier`, `Carried`, `Schedules`, `ScheduledBy`, `FeedbackAt`, `FeedbackFor`), built by `link_lines`. Each target is a clickable chip with its layer and a condensed name (`PDSCH 981.10` for PHY, the message name otherwise). Above 6 chips, the others go in a `+N` menu. ACK bits are drawn as colored squares.
- `Pending` shows *pending…*, `NotFound` shows *not found*, `NotApplicable` hides the line.
- The body of the message is shown only when *Show full message* is on.

### 4.3. Technology Detection Enhancement
**Two-tier detection system:**

1. **Primary**: File header parsing (existing)
   - Looks for `nr_arfcn` (5G) or `earfcn` (4G) in Cell line
   
2. **Fallback**: RRC canal name inference (new)
   - If technology is `Unknown` after header parsing
   - Checks first RRC trace canal name:
     - Ends with `"-NR"` → `Technology::NR`
     - Otherwise → `Technology::LTE`
   - Applied during file parsing in `file_handler.rs`

**Benefits:**
- Works even when file headers are missing
- Propagates to all panels automatically
- Displayed in Logical Channels panel

### 4.4. Logical Channels Panel Update
**New display:**
```
[----] [----] [----] [Downlink] [----] [----] [----]
[    ] [Techno: LTE (4G)] [    ] [----] [Uplink] [----]
```

Shows technology (LTE/NR) in the channel grid for quick reference.


### 4.5. Technical Details

**Array Indexing Implementation:**
```rust
// Supports syntax like "field[0].nested[1].value"
if let Some(bracket_pos) = part.find('[') {
    let field_name = &part[..bracket_pos];
    let index_str = &part[bracket_pos+1..part.len()-1];
    
    current = current.get(field_name)?;
    
    if let Value::Array(arr) = current {
        let index: usize = index_str.parse().ok()?;
        current = arr.get(index)?;
    }
}
```

**Technology Inference:**
```rust
// In file_handler.rs during batch processing
if data.metadata.technology == Technology::Unknown {
    for trace in &traces {
        if let AdditionalInfos::RRCInfos(infos) = &trace.additional_infos {
            if infos.canal.ends_with("-NR") {
                data.metadata.technology = Technology::NR;
            } else {
                data.metadata.technology = Technology::LTE;
            }
            break;
        }
    }
}
```

### 4.5. Files Modified

**New Files:**
- `tramex/src/panels/bst_config.rs` - New RRC field viewer panel

**Modified Files:**
- `tramex/src/panels/mod.rs` - Added bst_config module
- `tramex/src/frontend.rs` - Integrated RRC Field Viewer panel
- `tramex/src/panels/panel_message.rs` - UI improvements, moved display_log function
- `tramex/src/utils.rs` - Removed display_log (moved to panel_message.rs)
- `tramex/src/panels/logical_channels.rs` - Added technology display
- `tramex-tools/src/interface/interface_file/file_handler.rs` - Technology inference logic
- `tramex-tools/src/interface/parse_config.rs` - Technology enum and FileMetadata


---

## 5. WebSocket Connection Debugging Guide

#### Implementation Date
2025-11-27

### 5.0. Overview
#### 5.0.1. Current Situation

You're receiving the initial "ready" message from the Amarisoft server but not seeing subsequent log messages.

#### 5.0.2. Root Cause

**The Amarisoft WebSocket server uses a REQUEST-RESPONSE pattern**, not a push model:

1. ✅ Server sends "ready" message when you connect
2. ❌ **You must send `log_get` requests to receive logs** (this is not happening automatically)
3. ❌ Server only sends log data in response to your `log_get` requests


#### 5.0.3. Next Steps

1. **Run your application** and check the logs for the emoji indicators (🔵 📨 📤 ✅)
2. **Click the Next button** to trigger a `log_get` request
3. **Check if you see the request being sent** (📤 messages)
4. **Check if you receive a response** (🔵 and 📨 messages)
5. **If no response**, check the Amarisoft server configuration for screen settings

### 5.1. How Your Application Works

#### 5.1.1 Message Flow:
```
1. Connect → Server sends "ready" message
2. User navigates (clicks Next) → Triggers `should_get_more_log = true`
3. `get_more_data()` is called → Sends `log_get` request to server
4. Server responds → `try_recv()` receives the log data
```

#### 5.1.2. The Problem:
- `try_recv()` is called every frame to check for incoming messages ✅
- `get_more_data()` sends the request to the server ✅
- **BUT** `get_more_data()` is only called when:
  - You click the "Next" navigation button
  - You're near the end of loaded events (preloading)
  - `should_get_more_log` is set to `true`

### 5.2. Debugging Steps

#### 5.2.1. Check the Logs

I've added comprehensive logging to help you debug. Run your application and look for these log messages:

```
✅ WebSocket connection opened successfully
✅ Received 'ready' message from server: ENB
💡 Server is ready. You need to click 'Load More' or enable auto-loading to request logs.
```

#### 5.2.2. Trigger a Request

After connecting, you need to trigger a `log_get` request. Try one of these:

**Option A: Click the Navigation Button**
- Click the "Next" button in your navigation panel
- This should trigger `get_more_data()` and you'll see:
  ```
  📤 Sending log_get request: ...
  📤 JSON request: {"timeout":1,"min":64,"max":1024,...}
  ```

**Option B: Check if Auto-Loading Works**
- The code has preloading logic that should automatically request more data
- But it only works if you have some events already loaded

#### 5.2.3. Watch for Server Response

After sending a request, you should see:
```
🔵 WebSocket event received: Message(...)
📨 Raw WebSocket text message: {"message":"log_get","logs":[...]}
```

If you DON'T see the server response, the problem is with the server or network.

### 5.3. Common Issues

#### 5.3.1. "Screens" on Amarisoft Server

Amarisoft servers often require you to enable "screens" to receive log data:

**Check if screens are enabled:**
```bash
## Connect to your Amarisoft VM
ssh user@137.194.194.35

## Check screen configuration
## Look for screen settings in your ENB configuration file
```

**Typical screen configuration in `enb.cfg` or `mme.cfg`:**
```
log_options: {
    // Enable screens
    screens: [
        {
            name: "ENB",
            layers: ["rrc", "nas", "s1ap"],  // Specify which layers to log
        }
    ],
}
```

#### 5.3.2. Layer Filters

Your `log_get` request includes layer filters. Make sure:
1. The layers you're requesting are enabled on the server
2. The layers match what the server is configured to send

**Check your layer configuration:**
- Open **Settings → Layers** in your app (or select a panel group in the toolbar to apply a preset)
- Make sure at least one layer is enabled (e.g., RRC, NAS, S1AP)

#### 5.3.3. Server Not Sending Data

The server might not have any data to send if:
- No UE (User Equipment) is connected
- No traffic is being generated
- The layers you're requesting have no activity

### 5.4. Testing with a Simple Request

You can test the WebSocket connection manually using a WebSocket client:

```javascript
// Connect to the server
const ws = new WebSocket('ws://137.194.194.35:9001');

ws.onopen = () => {
    console.log('Connected');
    
    // Wait for ready message, then send a log_get request
    setTimeout(() => {
        const request = {
            message: "log_get",
            message_id: 1,
            timeout: 1,
            min: 64,
            max: 1024,
            layers: {
                rrc: "Debug",
                nas: "Debug",
                s1ap: "Debug"
            },
            headers: false
        };
        ws.send(JSON.stringify(request));
        console.log('Sent log_get request');
    }, 1000);
};

ws.onmessage = (event) => {
    console.log('Received:', event.data);
};
```

### 5.5. Files Modified

I've added logging to:
- `tramex-tools/src/interface/websocket/ws_connection.rs`
  - Line 115: Log all WebSocket events
  - Line 122: Log all raw text messages
  - Line 74-77: Log all outgoing requests
  - Line 148-149: Log ready message with helpful hint

All logs use `log::info!()` so they'll be visible by default.


---

## 6. Event-Driven Architecture (Observer Pattern)

#### Implementation Date
2025-11-09 : Implementation
2026-03-11 : Clean up the legacy system
2026-12-09 : `CellState` shared by the panels (section 6.10)
2026-12-11 : `on_relations_updated` notification
2026-12-15 : PDCCH configuration kept by trace index

### 6.0. Overview
Refactored the application to use an event-driven architecture with the Observer pattern, replacing the legacy polling-based system with a reactive, notification-based approach.

### 6.1. Architecture

**Core Components:**

1. **Application Controller** - Central orchestrator
   - Owns `EventStore` (all event data)
   - Owns `EventBus` (notification dispatcher)
   - Owns `CellState` (configuration tracked in trace order, see 6.10)
   - Owns `DataSource` (File/WebSocket I/O)
   - Coordinates event flow and navigation

2. **EventStore** - Event data management
   - Single source of truth for all events
   - Maintains current index for navigation
   - Provides O(1) access to events

3. **EventBus** - Observer pattern implementation
   - Dispatches notifications to all subscribers
   - Four notification types:
     - `on_event_added` - New event received
     - `on_event_focused` - User navigated to event
     - `on_relations_updated` - Earlier events gained links from events loaded since (section 7.4.3)
     - `on_events_cleared` - Data cleared

4. **EventSubscriber Trait** - Panel interface
   - All panels implement this trait
   - Receive notifications automatically
   - No manual polling required

### 6.2. Data Flow

**Loading Events:**
```
DataSource → Application.update()
          → EventStore.add_events()
          → for each event: CellState.apply()
          → EventBus.notify_event_added()
          → All panels' on_event_added()  (EventContext carries the CellState)
```

**Navigation:**
```
User clicks Next → Application.navigate_next()
                → EventStore.go_next()
                → EventBus.notify_event_focused()
                → All panels' on_event_focused()
```

**Auto-Loading (WebSocket):**
```
Frame loop → Application.update()
          → DataSource.poll()
          → New events processed
          → Auto-navigate to latest
```

### 6.3. Key Benefits

| Aspect | Old System | New System |
|--------|-----------|------------|
| **Event Processing** | Loop through all events on navigation | Process once when added |
| **Data Ownership** | Scattered across Data, TrameManager, panels | Single EventStore |
| **Navigation** | Coupled with processing | Separate: data vs. UI focus |
| **Adding Panels** | Manually wire in multiple places | Implement EventSubscriber trait |
| **Testing** | Hard to test individual parts | Easy to mock components |

### 6.4. API Examples

**Basic Usage:**
```rust
// Create application
let mut app = Application::new();

// Register panels
app.subscribe(Box::new(Chronograph::new()));
app.subscribe(Box::new(RRCStatusPanel::new()));

// Set data source (File or WebSocket)
app.set_data_source(Box::new(file_source));

// Main loop
loop {
    app.update()?;  // Poll data, process events, notify panels
    
    // Navigation
    if next_clicked {
        app.navigate_next();
    }
}
```

**File Loading Strategies:**
```rust
// Load entire file immediately
FileSource::new(path, FileLoadingStrategy::Immediate)

// Load in batches on demand
FileSource::new(path, FileLoadingStrategy::OnDemand { batch_size: 1000 })

// Progressive loading with delays
FileSource::new(path, FileLoadingStrategy::Progressive { 
    batch_size: 500, 
    delay_ms: 100 
})
```

### 6.5. Panel Implementation

Panels implement `EventSubscriber`:

```rust
impl EventSubscriber for Chronograph {
    fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // Process event data (extract info, update state)
        if let AdditionalInfos::RRCInfos(infos) = &event.additional_infos {
            self.add_arrow(infos, index);
        }
    }
    
    fn on_event_focused(&mut self, event: &Trace, index: usize, context: &EventContext) {
        // Update UI (scroll, highlight)
        self.current_index = index;
        self.should_scroll = true;
    }
    
    fn on_events_cleared(&mut self) {
        // Clean up
        self.arrows.clear();
    }
}
```

### 6.6. Performance Characteristics

**Memory:**
- Single copy of events in EventStore
- No duplication across panels
- Bounded collections (e.g., max 500 arrows in Chronograph)

**CPU:**
- O(1) event addition to store
- O(n) notification where n = number of subscribers
- O(1) navigation between events

**I/O:**
- File: Configurable batch size (1-4096 events)
- WebSocket: Server-controlled with timeout
- Non-blocking: poll() never blocks main thread

### 6.7. Files

- `tramex/src/event_system/mod.rs` - Module exports
- `tramex/src/event_system/application.rs` - Application controller
- `tramex/src/event_system/event_bus.rs` - Observer pattern dispatcher
- `tramex/src/event_system/event_store.rs` - Event data management
- `tramex/src/event_system/data_source.rs` - DataSource trait
- `tramex/src/event_system/file_source.rs` - File DataSource
- `tramex/src/event_system/websocket_source.rs` - WebSocket DataSource
- `tramex/src/event_system/integration.rs` - `create_application_with_panels()` factory
- `tramex-tools/src/interface/cell_state/` - `CellState` sections (section 6.10)
- `tramex/src/frontend.rs` - Integrated Application controller
- `tramex/src/panels/*.rs` - All panels implement EventSubscriber

### 6.8. Legacy Cleanup (2025-03-11)

Removed legacy migration scaffolding:
- `EventSystemBridge` struct and all methods
- `should_use_new_system()` env-var toggle
- `add_event()` (unused singular method)
- `TRAMEX_USE_NEW_EVENT_SYSTEM` env var from `.cargo/config.toml`
- Legacy comments throughout `application.rs` and `frontend.rs`

**Still in place** (requires `Handler` trait refactoring):
- `FrontEnd.data: Data` — handlers still write into `Data`
- `Handler → Data → add_events() → Application` transfer pipeline
- `sync_metadata_from_data()` bridge

### 6.9. Future Enhancements

1. **Per-UE state sections**: RRC, bearers, identity and RAN config are global; only the PDCCH section is per UE (see 6.10)
2. **Complete DataSource migration**: Replace `Handler` trait with `DataSource`, remove `Data` middleman
3. **Advanced features**: Event filtering, search, bookmarks, export/import

### 6.10. CellState: Configuration Tracked in Trace Order

Implementation : 2026-12-09

#### Problem

Several panels each rebuilt the same kind of state on their own: the RRC state machine, the bearers, the NAS identity, the SIB fields and (for the Resource Blocks panel) the PDCCH configuration. Each kept its own history and binary search by trace index, and the RRC ASN.1 was parsed once per panel. These are properties of the cell and its UEs, not of one panel.

#### Design

`CellState` (`tramex-tools/src/interface/cell_state/`) is owned by `Application` and split in sections, one file each:

| Section | Tracks | Navigation |
|---------|--------|------------|
| `pdcch` | CORESET0 + search space 0 (metadata), SIB1 common search spaces, per-UE RRC `pdcch-Config` | `History<PdcchConfig>` for the cell and for each (Node, `ue_id`): `cell_at(index)`, `ues_at(index)`. The Resource Blocks panel resolves its cells when the event is added (section 8.2.4) |
| `rrc` | Idle / inactive / connected state machine per technology, with the shortcut for sessions observed mid-way | `History<RrcStatus>` |
| `bearers` | SRB / DRB state machines | `History<Bearers>` |
| `identity` | NAS identity (GUTI, PDU session, QoS rules, TAI) | `History<NasIdentity>` |
| `ran_config` | SIB1/2/3 fields (configurable field mappings) and NSSAI | `History<RanConfig>` |

`History<T>` stores values by trace index: `push(index, value)` (ordered; same index replaces, older index ignored), `at(index)` (value in force: last entry at or before), `latest()` and `changed_at(index)` (the trace itself changed the value, used for the arrows). Sections that do not change on a given trace push nothing, so repeated SIB broadcasts add no entry.

#### Data flow

```
Application.update()
  -> metadata change: cell_state.set_metadata()   (resets the sections, seeds CORESET0 and the technology)
  -> EventStore.add_events()
  -> for each new event, in order:
       cell_state.apply(event, index)             (advances every section)
       EventBus.notify_event_added(event, index, &EventContext { cell_state, .. })
  -> navigation: EventBus.notify_event_focused(.., &EventContext { cell_state, .. })
```

- `EventContext` has a `cell_state` field. The state is advanced **one event at a time**, so during `on_event_added` a panel sees the configuration in force at that event, and during `on_event_focused` it can query any earlier point through the histories.
- `Application` resets the state in `clear_all` and on metadata change.
- Panels keep only display fields and a snapshot for the focused index: RRC Status, Bearer Status, Identity and RAN Config (`bst_config.rs`) no longer parse or keep histories. The Resource Blocks panel resolves PDCCH cells from `cell_state.pdcch`.

#### Behaviour notes

- Before the first change of a section the empty / idle state is shown (previously the panels kept a stale value from a later event when navigating backward).
- Identity and RAN config now follow the focused index; they used to persist after a navigation.
- The sections are global except `pdcch`, which is per UE (`ue_id`).
- **Merged logs** (section 15): `rrc`, `bearers`, `identity` and `ran_config` only take gNB rows (`Trace::is_backbone`), so they give what the gNB Capture alone would. `pdcch` takes the rows of every Node: a SIB1 describes the same cell whichever Node logged it (the gNB Capture often has none), and the per-UE configurations are keyed by (Node, `ue_id`) because each Node numbers its UEs on its own. A configuration learned from one Node is not used for the rows of the other.

#### Files

- `tramex-tools/src/interface/cell_state/mod.rs` - `CellState`, `History`
- `tramex-tools/src/interface/cell_state/{pdcch,rrc,bearers,identity,ran_config}.rs` - Sections
- `tramex-tools/src/interface/coreset.rs` - CORESET / search space model used by the `pdcch` section
- `tramex/src/event_system/{application,event_bus}.rs` - Ownership, `EventContext::cell_state`, per-event update
- `tramex/src/panels/{rrc_status,bearer_status,identity,bst_config,resources_blocks}.rs` - Panels reading the state

---

## 7. Trace Association System

#### Implementation Date
2025-01-11 : NAS/RRC and NGAP/NAS relations  
2026-12-02 : PHY carrier relations (MAC/RLC/PDCP/RRC/NAS → PHY), frame:slot on chronograph arrows, carrier focus in radio panels  
2026-12-11 : `Associator` with pending searches (7.4.3), HARQ feedback links (7.7), association per Node in merged logs (7.4.4)  
2026-12-16 : Scheduling links, PDCCH → PDSCH/PUSCH (7.8); PHY carriers searched by time (7.1.2)

### 7.0. Overview
A flexible, rule-based system for linking related protocol messages across layers, enabling visibility into parent/child relationships between traces.

Four families of relations are computed:
- **Protocol relations**: NAS ↔ RRC and NGAP ↔ NAS, matched on the NAS binary content.
- **PHY carrier relations** (added 2026-12): MAC, RLC, PDCP, RRC and NAS traces are linked to the PHY trace (PUSCH/PDSCH) that carries them over the air, see [ToPhyRule](#tophyrule).
- **HARQ feedback links** (added 2026-12-11): PDSCH → PUCCH/PUSCH carrying its ACK, see section 7.7.
- **Scheduling links** (added 2026-12-16): PDCCH → the PDSCH/PUSCH it schedules, see section 7.8.

### 7.1. Key Principles

#### 7.1.1. Parent-Child Relationships

Each `Trace` contains a `TraceRelation` that stores its associations:

**TraceRelation** holds six `AssociationStatus` fields:
```rust
pub struct TraceRelation {
    pub parent: AssociationStatus,  // Traces that carry this one
    pub child: AssociationStatus,   // Traces carried by this one
    pub feedback_at: AssociationStatus,   // On a PDSCH: the uplink trace carrying its ACK
    pub feedback_for: AssociationStatus,  // On an uplink trace with ACK bits: the PDSCHs it answers
    pub schedules: AssociationStatus,     // On a PDCCH: the PDSCH/PUSCH it schedules
    pub scheduled_by: AssociationStatus,  // On a PDSCH/PUSCH: the PDCCH scheduling it
}
```

**AssociationStatus** represents the state of an association search:
```rust
pub enum AssociationStatus {
    NotComputed,           // Not yet processed
    Found(Vec<usize>),     // Found related trace indices
    Pending,               // No match yet, the search window is not fully loaded
    NotFound,              // Searched but no match found
    NotApplicable,         // Layer doesn't support associations
}
```

**Why `Vec<usize>` for multiple associations?**  
This is specific to **NAS**, which is carried by both RRC (radio layer) and NGAP (core network). A NAS message can have two parents simultaneously. For logic convenience and consistency, this multi-parent support has been applied to all layers, and extended to children as well for shared logic and possible evolution.

With the PHY carrier relations, the PHY trace is stored as an additional parent: a NAS trace can now have `parent = [RRC, PHY]` (or `[NGAP]` on the core side), and a PUSCH/PDSCH lists all the MAC/RLC/PDCP/RRC/NAS traces it carries as children. Code reading `get_parent_index()` (first parent only) must keep this in mind.

**Direction and UE id on `Trace`**  
To match any layer against PHY, `Trace` carries two generic fields, filled for every layer instead of being duplicated in each `AdditionalInfos` variant (MAC/RLC/PDCP use `AdditionalInfos::None`):
```rust
pub direction: Direction,  // UL / DL / TO / FROM / NA
pub ue_id: Option<u64>,    // UE id (hex in logs), None for broadcast "-" or absent
```
- **File mode**: read from the first log line, 3rd field = direction, 4th field = UE id (only for PHY, MAC, RLC, PDCP, RRC and NAS).
- **WebSocket mode**: taken from the message header in `build_trace`.

The `direction` already present in `AdditionalInfos` variants is unchanged.

#### 7.1.2. Window-Based Search

Associations are found by searching within a **configurable window** around the source trace:

```
         ←──── window ────→              ←──── window ────→
    [...][candidate][candidate][SOURCE][candidate][candidate][...]
              <-                    ↑                  ->
         search_backward      current trace      search_forward
```

- **Protocol window**: 24 traces in each direction (`ASSOCIATION_SEARCH_WINDOW`, NAS/RRC and NGAP/NAS). NGAP, NAS and RRC are matched on the NAS bytes, so a far trace cannot be taken by mistake.
- **PHY window**: 50 ms in each direction (`PHY_CARRIER_WINDOW_MS`), whatever the number of traces in between.
- **Configurable**: each rule gives its `window()`, a `SearchWindow::Traces` or `SearchWindow::Milliseconds`. Both can be changed at runtime in **Settings → Parameters** (`AssociationRules::with_windows(protocol_window, phy_window_ms)`).

**Why the PHY window is a time** (since 2026-12-16, it was 64 traces before). Nothing in a MAC, RLC or PDCP trace names its PUSCH/PDSCH: the nearest one is taken, so the distance is the only guard against a wrong link. A number of traces is a poor one:

- *Too short under load*: a UE logs each packet on several layers (IP, PROD, PDCP, RLC) before the one PUSCH that carries them all. In `full/ue-export.log`, 969 messages had their PUSCH more than 64 traces away, yet at most 27 ms later.
- *Too long when idle*: when the right PUSCH/PDSCH is not in the log, 64 traces can span seconds. An RRC setup of `gnb-test-1.log` was linked to a PDSCH sent 2 s later.

On the Captures we have, plausible links are at most 27 ms long and the next ones start at 63 ms.
A longer window costs almost nothing, since the search stops at the first carrier.

The two timestamps are compared on the gNB's clock: in a merged log a Merged row has the gNB's timestamp, so the offsets of `# Tramex-Inputs:` (`FileMetadata::clock_offsets`) are added to the other Nodes' rows. The gap is taken modulo one day, for Captures that run over midnight.

#### 7.1.3. Preferred Direction

Rules specify which direction to search first based on the trace's communication direction:

```rust
pub enum SearchDirection {
    BackwardFirst,   // Search past traces first, then future
    ForwardFirst,    // Search future traces first, then past
    BackwardOnly,    // Only search past traces
    ForwardOnly,     // Only search future traces
}
```

**Typical usage:**
- **Uplink (UL/TO)**: Search backward first (carrier came before because the ENB/GNB is reading encapsulation with lower level first)
- **Downlink (DL/FROM)**: Search forward first (carrier comes after because the ENB/GNB is encapsulating higher level first)

The rule above is the gNB view. The direction actually depends on the **log perspective** (`FileMetadata::source`: UE, ENB/gNB or MME, read from the `# lteue/lteenb/ltemme version` header or the `src`/`model` field of `# Metadata:`), stored in `AssociationRules::perspective`:

- **Received message**: its carrier (parent) is logged before it, the messages it carries (children) after.
- **Sent message**: the carried messages (children) are logged before it, its carrier (parent) after.
- UL is received by the gNB and the MME and sent by the UE; DL is the opposite. TO/FROM are relative to the logging node (FROM = received, TO = sent).

`SearchDirection::for_relation(perspective, direction, search_parent)` returns backward when `received == search_parent`. This is the default `preferred_direction()`; `ToPhyRule` uses its strict variant (`.strict()` → `…Only`).

| Perspective | Example | Search |
|-------------|---------|--------|
| gNB | UL MAC → PHY | backward |
| gNB | DL MAC → PHY | forward |
| UE | DL MAC → PHY | backward |
| UE | UL MAC → PHY | forward |
| gNB / MME | NGAP TO → NAS child | backward |
| gNB / MME | NGAP FROM → NAS child | forward |

The former "inconsistency" between `from_direction` (FROM → backward) and `NgapToNasRule` (FROM → forward) came from the first searching a parent and the second a child; `for_relation` covers both and the overrides were removed.

#### 7.1.4. Message Filtering

Rules can filter which messages are eligible for association:

- **`valid_source_messages()`**: Only process source traces with these message names
- **`valid_target_messages()`**: Only consider targets with these message names

This prevents false matches between unrelated message types.

#### 7.1.5. Relationship Direction (`source_is_child`)

Each rule defines whether the source trace is the child or parent:

| `source_is_child` | Source Role | Target Role | Example |
|-------------------|-------------|-------------|---------|
| `true` | Child | Parent | NAS finds its RRC carrier |
| `false` | Parent | Child | NGAP finds the NAS it carries |

### 7.2. Architecture

```
┌─────────────────────────────────────────────────────────┐
│                 AssociationRules                        │
│         (Collection of rule implementations)            │
└─────────────────────────────────────────────────────────┘
                          │
                          ▼
┌─────────────────────────────────────────────────────────┐
│                   TraceMatcher                          │
│  - find_relative(source, rules) → AssociationStatus    │
│  - search_backward() / search_forward()                │
└─────────────────────────────────────────────────────────┘
                          │
                          ▼
┌─────────────────────────────────────────────────────────┐
│                   TraceRelation                         │
│  - parent: AssociationStatus (Vec<usize>)              │
│  - child: AssociationStatus (Vec<usize>)               │
└─────────────────────────────────────────────────────────┘
```

### 7.3. AssociationRule Trait

```rust
pub trait AssociationRule {
    // Layer configuration
    fn source_layer(&self) -> Layer;
    fn target_layer(&self) -> Layer;

    // Skip the search for this source trace (returns NotApplicable)
    fn applies_to(&self, source: &Trace, perspective: SourceLog) -> bool { true }
    
    // Core matching logic
    fn matches(&self, source: &Trace, candidate: &Trace) -> bool;
    
    // Search behavior
    fn window(&self) -> SearchWindow { SearchWindow::Traces(24) }
    fn preferred_direction(&self, source: &Trace) -> SearchDirection;
    
    // Filtering
    fn valid_source_messages(&self) -> &[&str] { &[] }
    fn valid_target_messages(&self) -> &[&str] { &[] }
    
    // Relationship direction
    fn source_is_child(&self) -> bool { true }
}
```

### 7.4. Computation Flow

#### 7.4.1. Associator::advance()

Main entry point that processes traces and builds relationships (simplified):

```rust
pub fn advance(
    &mut self,
    events: &mut [Trace],
    rules: &AssociationRules,
    from: usize,              // first trace of the new batch
    metadata: &FileMetadata,  // numerology and technology
) -> Vec<usize> {             // earlier traces whose relation changed
    for index in pending.chain(from..events.len()) {
        // 1. Get applicable rules for this trace's layer
        let applicable_rules = rules.rules_for_layer(&layer);
        
        // 2. If no rules apply, mark as NotApplicable
        if applicable_rules.is_empty() {
            trace.relation.set_parent_not_applicable();
            continue;
        }
        
        // 3. Try each rule until match found
        for rule in applicable_rules {
            let status = TraceMatcher::find_relative(index, events, rule);
            
            if let AssociationStatus::Found(targets) = status {
                // 4. Set bidirectional relationship based on source_is_child
                if rule.source_is_child() {
                    trace.add_parent(target);      // source is child
                    target.add_child(index);       // target is parent
                } else {
                    trace.add_child(target);       // source is parent
                    target.add_parent(index);      // target is child
                }
            }
        }
    }
}
```

#### 7.4.2. rules_for_layer()

Returns all rules where the given layer is the **source layer**:

```rust
pub fn rules_for_layer(&self, layer: &Layer) -> Vec<&dyn AssociationRule> {
    self.rules.iter()
        .filter(|r| r.source_layer() == *layer)
        .collect()
}
```

This means:
- When processing a **NAS** trace → `NasToRrcRule` applies (NAS is source, finds RRC parent)
- When processing an **NGAP** trace → `NgapToNasRule` applies (NGAP is source, finds NAS child)

#### 7.4.3. Links Across Batches

Since 2026-12-11 the `Associator` (owned by `EventStore`) replaces the former lookback window, which reset and recomputed the last traces of the previous batch:

- A search that finds nothing while its window reaches past the loaded traces is `Pending`, not `NotFound`. It is tried again with every new batch, until its window is fully loaded.
- `Associator::finish` ends the searches still pending once the source has no more data (`EventStore::set_complete`).
- Both return the earlier traces whose relation changed. `Application` sends them to the panels with `on_relations_updated`, so the Message panel, the HARQ panel and the chronographs refresh only these.

Loading a file in batches therefore gives the same links as loading it at once.

#### 7.4.4. Merged Logs

In a merged log, rows of several Nodes are interleaved. `CaptureOrder` gives the search window of each trace **in its own Node's Capture order**, so the links are those each Capture gives when opened alone. The search direction follows the perspective of the Node that logged the trace.

### 7.5. Chronograph Integration

Related traces are visually highlighted:
- **Current trace**: Bright blue
- **Parent/child traces**: Lighter blue
- **Other traces**: Theme-aware default color

Chronograph arrows are interactive: clicking an arrow writes its trace index under the shared `NAVIGATE_REQUEST_ID`, which the frontend forwards to `Application::navigate_to`. HARQ, Power, Chronograph RAN, and Chronograph MAC-RLC-PDCP use the same panel-to-frontend navigation mechanism.

#### 7.5.1. PHY carrier in the UI

Shared helpers in `tramex/src/panels/mod.rs`:

| Helper | Role |
|--------|------|
| `without_phy(indices, events)` | Removes PHY indices from parent/child lists, so chronograph highlighting is unchanged by the PHY relations |
| `phy_frame_slot(trace, events)` | `"frame:slot"` of the PHY carrier (first PHY parent), if any |
| `focus_phy(event, index, events)` | PHY trace to show for a focused event: the event itself if it is PHY, else its PHY carrier |

**Chronographs (RAN and MAC-RLC-PDCP):**
- Each `MessageArrow` stores `frame_slot: Option<String>`; the label becomes `"{frame}:{slot} {layer} - {message}"` (same format as the HARQ panel), or keeps `"{layer} - {message}"` when no carrier was found.
- DL carriers arrive after the higher-layer trace, possibly in the next batch: the arrows named by `on_relations_updated` get their `frame_slot` refreshed.
- In the RAN chronograph only RRC/NAS can get a prefix (NGAP/GTPU are never carried by PHY).

**Radio panels (Resource Blocks, Power, HARQ):**  
Each panel resolves the carrier inside its own `on_event_focused` with `focus_phy(event, index, context.all_events)`. The event bus, `EventSubscriber` and `Application::navigate_to` are untouched: no second focus event is emitted (which would replace the user selection or loop through `NAVIGATE_REQUEST_ID`), and the other panels still focus the trace the user picked.

| Panel | Behaviour when a non-PHY trace with a carrier is focused |
|-------|---------------------------------------------------------|
| Resource Blocks | `focused_trace_index`/`focused_phy_info` set to the carrier: grid centred and cells highlighted exactly like a directly focused PHY. When a PHY trace is selected itself, the blocks it is linked to (`linked`, from `related_rows`) are outlined, and `link_slots` gives the signs shown in the slot headers |
| Power | Window centred on the carrier's SFN, carrier sample highlighted when it has one |
| HARQ | `related: Vec<(LinkKind, usize)>` (the carrier, or the scheduling and feedback links of a PHY trace); related arrows keep the color of their HARQ process, with a light background and the sign of the link (`LinkKind::sign`) on the right, scroll and buffer rebuild target the carrier |

Without a carrier (no PHY logging, MIB, NGAP, GTPU…), behaviour is the same as before.

### 7.6. Implemented Rules

#### NasToRrcRule
| Parameter | Value |
|-----------|-------|
| Source Layer | NAS |
| Target Layer | RRC |
| `source_is_child` | `true` (NAS is child) |
| Window | 24 traces |
| Matching | Binary comparison (first 10 bytes) |
| Valid Source | All NAS messages |
| Valid Target | `dl information transfer`, `ul information transfer`, `rrc setup complete`, `rrc reconfiguration` |

#### NgapToNasRule
| Parameter | Value |
|-----------|-------|
| Source Layer | NGAP |
| Target Layer | NAS |
| `source_is_child` | `false` (NGAP is parent) |
| Window | 24 traces |
| Matching | Binary comparison (first 14 bytes) |
| Valid Source | `initial ue message`, `downlink nas transport`, `uplink nas transport`, `initial context setup request` |
| Valid Target | All NAS messages |

#### ToPhyRule
One generic rule, registered once per source layer (MAC, RLC, PDCP, RRC, NAS). Relations are always **XXX → PHY**, never PHY → XXX: every higher-layer trace is carried by a PHY trace, but most PHY traces (PDCCH, PUCCH, PRACH, retransmissions…) carry nothing, so searching from the higher layer is both correct and cheaper.

| Parameter | Value |
|-----------|-------|
| Source Layer | MAC, RLC, PDCP, RRC, NAS |
| Target Layer | PHY |
| `source_is_child` | `true` (PHY is parent) |
| Window | 50 ms (`PHY_CARRIER_WINDOW_MS`) |
| Search | UL/TO → `BackwardOnly`, DL/FROM → `ForwardOnly` |
| Skipped (`applies_to`) | Traces without direction, RRC MIB (`BCCH-BCH`, carried by PBCH which is not logged), messages logged by the core (it has no radio) |

Search ordering, confirmed on `gnb-64.log`:
- **UL**: `PUSCH → MAC → RLC… → PDCP…` (gNB decodes the lower layer first)
- **DL**: `PDCP/RLC… → MAC → PDCCH → PDSCH` (gNB encapsulates the higher layer first)

Strict `…Only` directions are used: with `…First`, the fallback would find the previous/next PUSCH/PDSCH, i.e. a wrong carrier.

Matching (`matches`):
1. Candidate must be a PHY trace whose air direction matches (UL/TO → UL, DL/FROM → DL). Direction is the primary criterion.
2. **UE id is a weak check**: rejected only if both traces have a UE id and they differ (RRC, RLC… often have none).
3. **RRC broadcast (BCCH, e.g. SIB1)**: carried by a `harq=si` PDSCH only.
4. A `harq=si` PDSCH never carries a regular UE message.
5. UL: `PUSCH` with a passing CRC (`crc=KO` carried nothing decoded).
6. DL: `PDSCH` (searching forward naturally finds the first transmission before retransmissions). PDCCH (DCI only), PUCCH and PRACH never match.

NGAP and GTPU have no PHY rule: they are not exchanged with the UE.


#### Note on Rule Direction

| Rule | Direction |
|------|-----------|
| `NgapToNasRule` | `source_is_child = false` |
| `NasToRrcRule` | `source_is_child = true` |

There is no particular reason for this difference. Both orders are valid. The variation was primarily for testing the full logic.

**Performance consideration:** There is no difference in performance between the two approaches. However, `source_is_child = false` could be slightly faster if the hex parsing is reused across matches instead of being parsed every time.


### 7.7. HARQ Feedback Links

Implementation : 2026-12-11 (`association/feedback.rs`)

A PDSCH sent at `frame.slot` with `k1=N` is answered `N` slots later by an uplink trace (PUCCH or PUSCH) carrying `ack=` bits.

- The link is made when **exactly one** trace with ACK bits exists for the same Node, `ue_id`, cell, RNTI and slot (modulo the SFN cycle), logged at most `FEEDBACK_WINDOW_MS` (100 ms) after the PDSCH.
- The slots per frame come from `dl_mu` (`slots_per_frame`, 20 when unknown).
- A PDSCH with no `k1` or `k1=0` is `NotApplicable`. It stays `Pending` until its Node has logged something past the window.
- Which bit answers which PDSCH depends on the HARQ-ACK codebook and is not resolved: every PDSCH pointing to a trace is linked to it.
- Known gap: on a UE Capture, the PUCCH answering Msg4 is logged with `rnti=0000`, so this one is not linked.

The parser keeps `cell` and `rnti` in `PHYInfos`, and `k1` in `PHYChannelData::Pdsch` for this.

### 7.8. Scheduling Links

Implementation : 2026-12-16 (`association/scheduling.rs`, `association/k0.rs`)

A PDCCH is linked to the data it schedules: `schedules` on the PDCCH, `scheduled_by` on the PDSCH or PUSCH. This is a relation of its own and not a parent/child one: a PDCCH announces the data, it does not carry it.

| DCI | Data | Slot of the data |
|-----|------|------------------|
| `0_x` | PUSCH | slot of the PDCCH + `k2`, logged on the PDCCH |
| `1_x` | PDSCH | slot of the PDCCH + `k0`, see below |
| `2_x` | none | `NotApplicable` |

- Both traces must have the same Node, cell and RNTI. A Merged row belongs to both Nodes; each Node numbers its cells on its own, so the cell of a Merged row (the gNB's) is not compared with the cell of a UE row.
- They are logged at most `SCHEDULING_WINDOW_MS` (50 ms) apart, in either order: a PDSCH can be logged just before its PDCCH.
- No link is made when several PDCCHs or several data traces qualify, or when the HARQ process or `rv_idx` of both traces are logged and differ. A missing value (no HARQ process for a SIB) is not a difference.
- **5G only**: on an LTE Capture both statuses are `NotApplicable`.

**`k0`** is not logged by any PHY trace. It is an optional field (0 when absent) of the entry `time_domain_rsc` of `pdsch-TimeDomainAllocationList`. `K0Lists` follows these lists while the traces are read: the one of the UE (RRC setup, then reconfigurations), else the one of SIB1. No Capture we have uses a `k0`, so this part is only tested on made-up messages.

**`harq_feedback_timing` is not `k1`**: it is an index in `dl-DataToUL-ACK` (a DCI `1_0` uses a fixed table instead: `k1` is the value + 1). The link does not need it, since the PDSCH logs its `k1` in slots. Likewise, `pucch_rsc` says *where* in the slot the UE answers, not *when*, and is not used.

Checked on the reference Captures: every PDCCH `1_x` finds its PDSCH, and the links of a merged log are the ones of each Capture alone.

| Capture | PDCCH → PDSCH | PDCCH → PUSCH |
|---------|---------------|---------------|
| gNB (`full`) | 1,704 of 1,704 | 282 of 288 |
| UE (`full`) | 5,041 of 5,041 | 765 of 765 |
| `gnb-test-1.log` | 1,795 of 1,795 | 19,225 of 19,225 |

Known gap: a Msg3 is scheduled by the RAR and not by a PDCCH, so it shows *not found*. Nothing in its trace tells it apart from a PUSCH whose PDCCH is missing.

### 7.9. Files

**New Files:**
- `tramex-tools/src/interface/association/mod.rs` - `Associator`
- `tramex-tools/src/interface/association/feedback.rs` - HARQ feedback links
- `tramex-tools/tests/test_feedback.rs`, `gnb_feedback.log`, `ue_feedback.log` - Feedback tests
- `tramex-tools/src/interface/association/scheduling.rs` - Scheduling links
- `tramex-tools/src/interface/association/k0.rs` - `k0` from the RRC lists
- `tramex-tools/tests/test_scheduling.rs` - Scheduling tests
- `tramex-tools/src/interface/association/relation.rs` - `TraceRelation`, `AssociationStatus`
- `tramex-tools/src/interface/association/rules.rs` - `AssociationRule` trait, implementations
- `tramex-tools/src/interface/association/matcher.rs` - `TraceMatcher`
- `tramex-tools/tests/gnb_phy_associations.log` - extract of `gnb-64.log` (UL/DL chains + MIB/SIB1) for `test_phy_associations`

**Modified for PHY carrier relations:**
- `tramex-tools/src/data.rs`, `tramex-tools/src/interface/parser/mod.rs` - `Trace::direction`, `Trace::ue_id`
- `tramex-tools/src/interface/association/rules.rs` - `ToPhyRule`, `applies_to()`, `with_windows()`, `SearchWindow`
- `tramex-tools/tests/test_associations.rs` - `test_phy_associations`
- `tramex/src/panels/mod.rs` - `without_phy`, `phy_frame_slot`, `focus_phy`
- `tramex/src/panels/chronograph.rs`, `chronograph_mac.rs` - `frame:slot` arrow prefix, PHY filtered from highlighting
- `tramex/src/panels/resources_blocks.rs`, `power_panel.rs`, `harq_panel.rs` - focus the PHY carrier

---

## 8. Resource Blocks Panel - 5G NR Resource Grid Visualization

#### Implementation Timeline
- **v1.0**: 2025-02-11 - Initial grid visualization
- **v2.0**: 2025-02-28 - HFN support, view modes, performance optimizations
- **v3.0**: 2026-12-09 - PDCCH placement from CORESET0 and RRC search spaces (section 8.1.5), reversed PRB axis (PRB 0 at the bottom), slots per subframe from `dl_mu`

#### Overview
A visual resource grid panel displaying 5G NR Physical Resource Block (PRB) allocations over time. Renders a scrollable matrix of **PRBs (y-axis) × Time (x-axis)** with two view modes: Symbol-level (detailed) and Slot-level (aggregated).

### 8.1. Key principles

#### 8.1.1. Frequency Axis

The Y axis is the frequency axis. 
There is no specific name for the unit, it will be referenced as **Physical Resource Blocks (PRB)**, although one PRB is a unit of frequency x time.\
One PRB is composed on multiple subcarriers, but this level of precision is not pertinent for the representation as it serves mainly for increasing the data output capacity.

Here, the Y axis is composed of 51 PRBs of 180KHz each. This can vary depending on the bandwidth configuration.

#### 8.1.2. Time Axis
The X axis is the time axis. 

- A **frame** is 10ms
- A **Subframe** is 1ms, 1/10th of a Frame.
- The number of **Slot** per Subframe can vary from 2 to 8 depending of the antenna configuration. It is commonly 2 slots per subframe, so 1 slot = 0.5ms
- There is 14 **Symbol** per Slot in 5G. This is the smallest allocation duration.

#### 8.1.3. PHY layer
The Traces from Amarisoft provide enough information through the PHY layer to build most part of the resource grid. (Unfortunately his does apply for PDSCH, where positions are more difficult to find)

Example of a PHY event : 

```10:32:35.169 [PHY] UL 0001 01 4601  476.19 PUSCH: harq=0 prb=15:34 symb=0:14 ...```

From there we can extract information to help us fill the grid : 

| Unit | PHY | Rendering |
|------|-----|-----------|
| PRB | `prb=15:34` | PRBs 15 → 48 |
| Symbol | `symb=0:14` | Symbols 0 → 13 |
| SFN | `476.19` | Frame 476 - Slot 19 |

The **System Frame Number (SFN)** takes only into account the Frame and Slot number, but we can construct the SubFrame number through the number of **Symbol per Frame (SpF)**. \
This gives us : Frame 476, SubFrame 9, Slot 1, Symbol 0-13

**Note:** The System Frame Number (SFN) is a 10-bit value that cycles every 1024 frames and does not include the **Hyper Frame Number (HFN)**. Therefore, we must infer the HFN by detecting SFN wraparound:

```
HFN: N, Frame 1023 → HFN: N+1, Frame 0
```

#### 8.1.4. SSB

There is another type of event which can be easily displayed but which are not in the traces but in the antenna configuration: **SSB**

```SSB: id=0 arfcn=630336 mu=1 L=8 period=20 offset=0 k_ssb=20 prb=15:21 symb=2```

From there we can extract information to help us fill the grid : 

| Unit | SSB | Rendering |
|------|-----|-----------|
| ID | `id=0` | -- |
| PRB | `prb=15:21` | PRBs 15 → 35 |
| Symbol | `symb=2` | Symbol 2 → 2 |
| SFN | `period=20` | Every 20ms (2 frames) |

#### 8.1.5. PDCCH and CORESET

A PDCCH line carries no PRB or symbol information:

```10:34:51.305 [PHY] DL 019f 01 479f   204.5 PDCCH: ss_id=2 cce_index=14 al=2 dci=0_1 k2=4 ...```

| Field | Meaning |
|-------|---------|
| `ss_id=2` | `searchSpaceId` (the 3GPP id): which search space the UE monitored |
| `cce_index=14` | First CCE of the PDCCH |
| `al=2` | Aggregation level: the PDCCH uses `al` CCEs (here 14-15) |

The location is derived from the radio configuration, in two steps:

- A **CORESET** defines *where* PDCCHs can sit: a set of PRBs (not necessarily contiguous) over 1 to 3 symbols, and how CCEs map onto them (non-interleaved, or interleaved with REG bundle size L, interleaver size R and shift).
- A **search space** defines *when* the UE looks (first monitored symbol, from `monitoringSymbolsWithinSlot`) and points to a CORESET by id.

**Units:** a REG is 1 PRB x 1 symbol, a CCE is 6 REGs, REGs are numbered time-first (across the symbols of a PRB, then the next PRB). A CCE maps to REG bundles (bundle `x` lands on `f(x) = x` if non-interleaved, or `(r*C + c + n_shift) mod N_bundles` with `x = c*R + r` if interleaved), and bundle REGs land on `prbs[reg / n_symb]`, symbol `first_symb + reg % n_symb`.

**Where the configuration comes from:**

| Source | Gives | Used for |
|--------|-------|----------|
| File header (`coreset0_prb`, `coreset0_idx`, `pci`, `ssb_mu`, `dl_mu`) | **CORESET0** (MIB): PRBs, duration from TS 38.213 Tables 13-1 / 13-4 (the table PRB count must match `coreset0_prb`), always interleaved with L=6, R=2, shift=PCI | `ss_id=0` (SIB1 scheduling), and any search space pointing to CORESET 0 |
| SIB1 (`pdcch-ConfigCommon`) | Common search spaces (e.g. id 1 -> CORESET0), initial BWP start from `locationAndBandwidth` (RIV, N=275) | Random access, paging, other system information |
| RRC setup / reconfiguration (`pdcch-Config`) | `controlResourceSetToAddModList` (bitmap of 6-PRB groups from the BWP start, duration, mapping), `searchSpacesToAddModList`, release lists | UE-specific search spaces (DCI 0_1 / 1_1) |

Example (`gnb-test-1.log`): `ss_id=2` -> CORESET 2 = 8 groups of 6 PRBs = 48 PRBs, 1 symbol, non-interleaved, so `cce_index=4 al=2` -> CCEs 4-5 -> PRBs 24-35, symbol 0.

**Rules:**
- Search space 0 is always CORESET0; its first symbol is assumed to be 0 (the real value comes from the `searchSpaceZero` table).
- An RRC setup starts a new per-UE configuration, a reconfiguration is applied as a delta (add/modify by id, remove on release). `Need M` fields absent in a modification keep their previous value.
- A search space or CORESET not (yet) configured is left unpainted.
- In a merged log, the SIB1 of any Node configures the cell, and a UE configuration applies to the rows of the Node that logged it (section 6.10).

**Limitations:** only the first `pdcch-Config` of a message is used (initial BWP, no BWP switching); PRB 0 of the grid is assumed to be the carrier start (`offsetToCarrier = 0` in the traces); only SSB/PDCCH with the same subcarrier spacing are supported for CORESET0; exports starting mid-session have no SIB1 or RRC setup, so their search spaces 1 and 2 stay unpainted; a UE RRC setup parsed before any SIB1 uses a BWP start of 0.

### 8.2. Architecture Principles

#### 8.2.1. Data Pipeline

As for every panel the events are parsed from the data source (File / Websocket) to the `Trace` format. \
This is where we extract the information from the events and store it in the `PHYInfos` struct based on the rules above. HFN is not present because is cannot be extracted from the PHY event itself.

``` rust
pub struct PHYInfos {
    pub direction: Direction, // Direction (UL or DL)
    pub channel_type: PHYChannelType, /// Channel type (PDSCH, PUSCH, etc.)
    pub frame: u16, /// Frame number
    pub slot: u8, /// Slot number within frame
    pub prb_start: u16, /// PRB start position
    pub prb_length: u16, /// PRB length (number of PRBs)
    pub symb_start: u8, /// Symbol start position within slot
    pub symb_length: u8, /// Symbol length (number of symbols)
}
```
When events are added to the trace, we process the `PHYInfos` and store them in a the `CachedPHYEvent` with the computed HFN.


#### 8.2.2. Event System Integration

The panel implements `EventSubscriber` for reactive updates:

```rust
impl EventSubscriber for ResourceBlocks {
    fn on_event_added(&mut self, event: &Trace, index: usize, _ctx: &EventContext) {
        // Cache PHY events with HFN
        if let AdditionalInfos::PHYInfos(phy) = &event.additional_infos {
            self.add_phy_event(index, phy.clone());
        }
    }
    
    fn on_event_focused(&mut self, event: &Trace, index: usize, _ctx: &EventContext) {
        // Track for highlight and auto-center grid
        self.focused_trace_index = Some(index);
        self.center_on_event(event);
    }
    
    fn on_events_cleared(&mut self) {
        self.clear_slots();
        self.start_limit = (0, 0, 0);
        self.end_limit = (0, 0, 0);
    }
}
```

**Auto-Centering:** When a PHY event is focused in the navigation panel, the Resource Blocks grid automatically scrolls to center on that frame/slot.


#### 8.2.3. Three-Dimensional Grid Model

For performance issues, it is not reasonable to think of building the whole grid : \
1s = 100 Frames = 1k SubFrames = 2k Slots = 28k Symbols \
One symbol column is one state ID of 8 bits x 51 PRBs = 51 octets \
So 1s = 1.39 Mo, 1 hour of trace is over 5Go, and this is without counting for indexing cost and other additional data per symbol.

Therefore, we need to build the grid on demand, only for the visible part of the trace.
We render N=10 frames before and after the focused event. With the possibility to navigate 1 Frame or 1 SubFrame. This also allows us to reduce the hell of scrolling headlessly on an infinite time axis.



The grid operates on three axes with distinct addressing strategies:

| Axis | Dimension | Addressing | Rendering |
|------|-----------|------------|-----------|
| **Y** | Frequency (PRBs) | 0 to n_rb_dl (e.g., 0-50) | Vertical scroll with sticky labels |
| **X** | Time (Symbols/Slots) | Symbol: 0-13 per slot<br>Slot: aggregated | Horizontal scroll with sticky headers |
| **X"** | Frame Window | Global slot index | Virtual scrolling with 200-slot (10 frames) window |

**Global Slot Addressing:**

We use the absolute slot position for indexing: 

```rust
// HFN-aware slot addressing for 1024-frame looping
pub type SlotAddress = (u32, u16, u16);  // (hfn, frame, slot)

// Global slot index for window positioning
let global_slot = (hfn as usize * 1024 + frame as usize) * slots_per_frame + slot;
```

#### 8.2.3 HFN-Aware Event Caching

5G NR frames loop every 1024 frames. Without Hyper Frame Number tracking, frame 0 at startup is indistinguishable from frame 0 after wraparound.

```rust
pub struct CachedPHYEvent {
    pub trace_index: usize,
    pub hfn: u32,  // Hyper Frame Number increments on wraparound
    pub phy_info: PHYInfos,
}

// Limits stored with HFN for correct range checking
pub struct ResourceBlocks {
    pub start_limit: (u32, u16, u16),  // (hfn, frame, slot)
    pub end_limit: (u32, u16, u16),
}
```

**Frame Wrap Detection:**
```rust
// Detect wraparound by large frame jump (more than -512 frames)
if frame < end_frame && (end_frame - frame) > 512 { // Wrapped: 1023 -> 0
    hfn = hfn.saturating_add(1);  // HFN += 1
}
```

However, because of the precision of the Amarisoft logger, we can have prior events (relative to the SFN) coming after the current event. So we need to be able to detect an anti-wrap.

```rust
// Detect anti-wraparound by large frame jump (more than +512 frames)
if frame > end_frame && (frame - end_frame) > 512 { // Anti-wrapped: 0 -> 1023
    hfn = hfn.saturating_sub(1); // HFN -= 1
}
```

#### 8.2.4. PDCCH Resolution

PDCCH events are resolved **when they are added**, not when the grid is drawn:

```rust
fn on_event_added(&mut self, event: &Trace, index: usize, context: &EventContext) {
    // The context holds the configuration in force at this event
    let pdcch_cells = match phy_info.channel_data {
        PHYChannelData::Pdcch { ss_id: Some(ss_id), cce_index: Some(cce), al: Some(al), .. } =>
            context.cell_state.pdcch.cells(event.node(), event.ue_id, ss_id, cce, al.into()),
        _ => Vec::new(),
    };
    self.add_phy_event(index, pdcch_cells, phy_info.clone());
}
```

- Events are notified in trace order and the `CellState` is advanced one event at a time (section 6.10), so the panel needs no RRC history of its own.
- `populate_grid_from_cache` only paints the cached `(PRB, symbol)` cells. An unresolved PDCCH (empty list) is **not painted**, never guessed.
- The tooltip of a PDCCH shows the search space, the CCE range and the aggregation level (a PDCCH has no `prb_length`).

### 8.3. Data Structures

#### 8.3.1 SlotGrid
```rust
pub struct SlotGrid {
    pub hfn: u32,               // HyperFrame number
    pub frame_number: u16,      // Frame (0-1023, wraps around)
    pub subframe_number: u16,   // Subframe (0-9)
    pub slot_number: u16,       // Slot within frame
    pub symbols: Vec<Vec<ResourceType>>,        // [prb][symbol] -> Resource Type 
    pub event_indices: Vec<Vec<Option<usize>>>, // [prb][symbol] -> trace index
    pub ssb_ids: Vec<Vec<Option<usize>>>,       // [prb][symbol] -> SSB index
}
```

#### 8.3.2 Resource Types
| Type | Color | Purpose |
|------|-------|---------|
| Empty | White | Unallocated |
| PDCCH | Dark green `0, 100, 0` | Downlink control |
| PUCCH | Light green `0, 200, 0` | Uplink control |
| PDSCH | Blue `0, 100, 200` | Downlink data |
| PUSCH | Cyan `0, 180, 180` | Uplink data |
| PRACH | Yellow `255, 220, 0` | Random access |
| SSB | Magenta `200, 0, 200` | Synchronization signal |
| DMRS | Red `200, 0, 0` | Reference signal |
| Guard | Dark gray `100, 100, 100` | Guard band |

### 8.4. UI Rendering

#### 8.4.1 Dual View Mode Architecture

The panel supports two visualization modes with shared underlying data:

```rust
pub enum ViewMode {
    Symbol,  // Detailed: 14 symbols × PRBs per slot
    Slot,    // Aggregated: 1 column per slot with priority-based color
}
```

**View Mode Characteristics:**

| Aspect | Symbol View | Slot View |
|--------|-------------|-----------|
| **Use Case** | Detailed analysis | Overview, pattern detection |
| **Cell Count** | 14 × PRBs × slots | PRBs × slots |
| **Resource Display** | Exact symbol allocation | Highest priority resource |
| **Performance** | Higher CPU (more cells) | Optimized (cached aggregation) |

**Priority Aggregation for Slot View:**

In case many resources are allocated to the same PRB and slot, we need to prioritize the most important one to be displayed.
```rust
// cf
impl ResourceType -> pub fn priority(&self)
```

#### 8.4.2 Sticky Header Rendering

Traditional `egui::Grid` cannot handle both sticky row headers (PRB labels) and sticky column headers (slot info). The panel uses a custom overlay approach:

**Implementation:**
- Single `ScrollArea::both()` contains the entire grid
- Headers/labels drawn as overlays using `painter` with viewport-relative coordinates
- Content rect calculations account for label/header dimensions

#### 8.4.3. Visible-Range Culling

Only render cells within the visible viewport for performance:

```rust
// Calculate visible ranges from scroll offset
let vis_start_slot = (scroll_offset_x / slot_width) as usize;
let vis_end_slot = ((scroll_offset_x + viewport_width) / slot_width) as usize + 1;
let vis_start_prb = (scroll_offset_y / cell_size) as usize;
let vis_end_prb = ((scroll_offset_y + viewport_height) / cell_size) as usize + 1;

// Clamp to actual data bounds
let vis_start_slot = vis_start_slot.min(total_slots);
let vis_end_slot = vis_end_slot.min(total_slots);
```

#### 8.4.4. Smart Border Drawing

Vertical-only borders with thickness indicating hierarchy:

| Border Type | Thickness | Purpose |
|-------------|-----------|---------|
| Symbol gap | 0.5px | Visual separation within slot |
| Slot boundary | 1.0px | Major time unit separation |
| Subframe gap | 2.0px | Frame structure boundary |

**No horizontal borders** - visual clarity through vertical separation only.

#### 8.4.5. Auto-Scroll & Focus Highlighting

Recentering the data window (`start_slot`) on a focused event is not enough: `egui::ScrollArea` keeps its own independent scroll offset, so the focused slot could still be rendered far outside the visible viewport, and switching `ViewMode` (Symbol ↔ Slot) changes `slot_width` drastically, invalidating any previous scroll position.

**Fix - explicit scroll request:**

```rust
// Set whenever focus changes or the view mode is toggled
self.scroll_pending = true;

// Inside the ScrollArea closure, once per pending request:
if self.scroll_pending {
    if let Some(slot_idx) = focused_global_slot.and_then(|g| g.checked_sub(self.start_slot)) {
        let target_rect = Rect::from_min_size(Pos2::new(slot_x, y_top), Vec2::new(slot_width, y_height));
        ui.scroll_to_rect(target_rect, Some(egui::Align::Center));
        self.scroll_pending = false;
    }
}
```

`Ui::scroll_to_rect` must be called from within the `ScrollArea`'s child `Ui` - it queues an animated scroll to bring the given rect into view regardless of the current offset, which fixes the "wrong X position until manual scroll" issue.

**Focus legend:** the header (slot/frame label) and PRB label corresponding to the focused event are highlighted with a translucent `theme.accent` fill + border, so the current position remains identifiable even after scrolling away:

| Element | Highlight condition |
|---------|----------------------|
| Slot/Frame header | `global_slot == focused_global_slot` |
| PRB label | `prb` within `[prb_start, prb_start + prb_length - 1]` |

### 8.5. Performance Optimizations

#### 8.5.1. Hot Path Optimizations

| Optimization | Before | After | Impact |
|--------------|--------|-------|--------|
| Limit checks | Per cell (14×PRBs×slots) | Per slot | -93% ops |
| Slot lookups | 3× per PRB | 1× cached | -85% lookups |
| Symbol passes | 3 separate loops | 1 combined | -67% iterations |
| Coordinate math | Per-cell computation | Hoisted to loop start | -99% redundant math |
| Tooltip strings | Allocated every frame | Deferred to callback | -95% idle allocations |

**Key Techniques:**

1. **Hoisted Coordinate Calculations:**
```rust
// Before: computed per cell (N × M × 14 times)
let y = content_rect.top() + header_height + (prb as f32 * cell_size);

// After: computed once
let grid_origin_y = content_rect.top() + header_height;
// In loop: just add offset
let y = grid_origin_y + (prb as f32 * cell_size);
```

2. **Early Exit Aggregation:**
```rust
// Inlined with early termination
for symb in 0..symbols_per_slot {
    let resource = slot.get(prb, symb);
    if resource.priority() >= 6 {  // PUSCH/PDSCH
        return *resource;  // Early exit, no need to scan remaining
    }
}
```

3. **Deferred Tooltip Allocation:**
```rust
// Before: always allocates
response.on_hover_text(format!("Frame {}", frame));

// After: allocates only when shown
response.on_hover_ui(|ui| {
    ui.label(format!("Frame {}", frame)); // Only runs on hover
});
```

### 8.6. Files

- `tramex/src/panels/resources_blocks.rs` - Panel implementation
- `tramex-tools/src/interface/layer.rs` - PHY layer visibility (default: on)
- `tramex-tools/src/interface/coreset.rs` - `Coreset` (CORESET0 and RRC CORESETs), `PdcchConfig`, CCE-to-PRB mapping
- `tramex-tools/src/interface/cell_state/pdcch.rs` - `PdcchSection`: search spaces / CORESETs in force (MIB, SIB1, RRC)
- `tramex-tools/tests/test_coreset.rs` - End-to-end test of the RRC setup of `gnb-test-1.log`

### 8.7. Usage

1. Load a file with PHY traces (PDSCH, PUSCH, PUCCH, PRACH)
2. Open Resource Blocks panel from Windows menu
3. Navigate events - grid auto-centers on focused PHY event
4. Toggle Symbol/Slot view for detail vs overview
5. Hover cells for detailed PHY allocation info
6. Adjust cell size for visibility of dense allocations

---

## 9. HARQ Panel - PHY Layer Visualization

#### Implementation Date
2026-03-12
2026-09-01 - Added filtering by HARQ process and click-to-navigate  
2026-12-11 - HARQ feedback of the focused trace highlighted (section 7.7), merged rows (section 15.4)  
2026-12-16 - UL and DL HARQ processes told apart in the filter, the legend and the colors (section 9.3); PDCCH of the focused trace highlighted (section 7.8)

### 9.0. Overview

The HARQ panel provides a chronograph-style visualization of PHY layer events, showing the communication flow between UE (User Equipment) and BST (Base Station). It displays PDCCH grants, PDSCH/PUSCH data transfers, and PUCCH feedback with color-coded HARQ process identification.


#### 9.0.1. Definitions
- **ndi**: New Data Indicator. Its value alone means nothing: for a given UE and HARQ process, a toggled value announces new data, the same value a retransmission
- **retx**: Retransmission count, 0 = first transmission, >0 = retransmission
- **rv_idx**: Redundancy Version index, 0-3 for different redundancy versions
- **crc**: Cyclic Redundancy Check, "OK" or "FAIL" for error detection

#### 9.0.2. Purpose
- Visualize the HARQ (Hybrid Automatic Repeat Request) process flow
- Track retransmissions via `retx`, `rv_idx`, and `crc` fields
- Understand ACK/NACK feedback timing
- Identify scheduling patterns by HARQ process number

#### 9.0.3. Supported Channels

| Channel | Direction | Role in HARQ |
|---------|-----------|--------------|
| **PDCCH** | DL | Control channel carrying DCI grants |
| **PDSCH** | DL | Downlink data (carries TB from gNB to UE) |
| **PUSCH** | UL | Uplink data (carries TB from UE to gNB) |
| **PUCCH** | UL | Uplink control (ACK/NACK feedback) |

### 9.1. Panel Layout

```
┌─────────────────────────────────────────────────────────┐
│                    UE              BST                  │
│                    │                │                   │
│  PDCCH dci=1_1     │ ◄──────────────┤  (DL grant)       │
│  PDSCH harq=0      │ ◄──────────────┤  (DL data)        │
│  PUCCH format=1    ├───────────────►│  ACK              │
│  PDCCH dci=0_1     │ ◄──────────────┤  (UL grant)       │
│  PUSCH harq=0      ├───────────────►│  crc=OK           │
│                    │                │                   │
├─────────────────────────────────────────────────────────┤
│  Process DL: [0] [1] [2] ...        (color legend)      │
│  Process UL: [0] [1] [2] ...                            │
└─────────────────────────────────────────────────────────┘
```

- **Vertical lifelines**: UE on left, BST on right
- **Arrows**: Direction indicates UL (→) or DL (←)
- **Labels**: Channel-specific info above each arrow
- **Legend**: Shows active HARQ processes with their colors, one row for DL and one for UL

### 9.2. Arrow Display

#### 9.2.1. Arrow Labels by Channel

| Channel | Label Format | Example |
|---------|--------------|---------|
| **PDCCH** | `PDCCH dci={format} ndi={} rv_idx={}` | `PDCCH dci=1_1 ndi=1 rv_idx=0` |
| **PDSCH** | `PDSCH retx={} rv_idx={}` | `PDSCH retx=0 rv_idx=0` |
| **PUSCH** | `PUSCH retx={} rv_idx={} crc={} ack={}` | `PUSCH retx=0 rv_idx=0 crc=OK ack=-` |
| **PUCCH** | `PUCCH format={} ack={}` | `PUCCH format=1 ack=1` |

#### 9.2.2. Color Coding

- **HARQ Process Colors** : Each process gets its own color, from two palettes of 16: `DL_HARQ_COLORS` and `UL_HARQ_COLORS`, the latter chosen away from the former.
- **PUCCH**: Uses neutral theme color (no HARQ process ID)
- **Focused arrow**: Highlighted with semi-transparent background bar
- Support Theme Colors

#### 9.2.3. Focus & Navigation

- When an event is focused in the navigation panel the corresponding arrow is highlighted with a colored background
- Clicking an arrow navigates to its corresponding trace through the shared `NAVIGATE_REQUEST_ID` mechanism
- It is possible to click on an arrow to focus on the corresponding event in the navigation panel

### 9.3. Filtering Logic

The panel automatically filters out non-HARQ events:

| Filtered Out | Reason |
|--------------|--------|
| `harq=si` | MIB/SIB broadcasts (system info, no HARQ) |
| PUCCH format!=1 | CSI (Channel State Info) only, no HARQ feedback |
| PDCCH without `harq_process` | DCI 1_0 for SIB (no HARQ) |
| PRACH | Random access, not HARQ |

If one HARQ process has been selected, only the corresponding arrows will appear in the panel. For a DL process, this includes the PUCCHs and PUSCHs acknowledging its PDSCHs (`HarqArrow::answers`, from the feedback links): the whole exchange PDCCH → PDSCH → ACK stays visible.

UL and DL HARQ processes are numbered apart, so a process is a `HarqProcess { way, id }` and not only its number. The way is the one of the **data**, not of the arrow: a PDCCH is always sent in DL, but its process is UL when its DCI is `0_x` (it schedules a PUSCH) and DL otherwise (`HarqProcess::scheduled_by`).

The process filtered on stays in the legend even when none of the arrows kept belongs to it, so that the filter can always be cleared. Processes of different UEs are not told apart.

### 9.4. PHY Trace Parsing

#### 9.4.1. PHYChannelData Structure

Channel-specific fields are stored in a dedicated enum:

```rust
pub enum PHYChannelData {
    Pdcch { 
        dci: String,                      // "0_1" or "1_1"
        k2: Option<u8>,                   // DCI 0_x only
        time_domain_rsc: Option<u8>,      // Entry of the time domain allocation list
        harq_process: Option<u8>, 
        ndi: Option<u8>,                  // New Data Indicator
        rv_idx: Option<u8>,               // Redundancy Version
        harq_feedback_timing: Option<u8>  // DCI 1_1 only
    },
    Pdsch { retx: Option<u8>, rv_idx: Option<u8> },
    Pusch { retx: Option<u8>, rv_idx: Option<u8>, crc: Option<bool>, ack: Option<bool> },
    Pucch { format: Option<u8>, ack: Option<bool> },
    None,
}
```

#### 9.4.2. Multi-Line PDCCH Parsing

PDCCH traces from Amarisoft span multiple lines:

```
10:32:35.169 [PHY] DL 0001 01 476.19 PDCCH: ss_id=2 cce_index=6 al=2 dci=1_1 k1=4
    harq_process=0
    ndi1=1
    rv_idx1=0
    harq_feedback_timing=1
```

The parser handles continuation lines with `parse_phy_lines()`.

#### 9.4.3. DCI Format Differences

| DCI Format | Direction | Specific Fields |
|------------|-----------|-----------------|
| **0_1** | UL grant | NA |
| **0_1** | UL grant with RNTI | `ndi=`, `rv_idx=` |
| **1_0** | DL grant with RNTI | NA |
| **1_1** | DL grant | `ndi1=`, `rv_idx1=`, `harq_feedback_timing=` |

#### 9.4.4. Format & Inferences from Amarisoft

Because the traces are logged from the BST's point of view, not all fields in PUSCH/PUCCH traces originate from the UE:

- **ACK**: Sent by the UE to acknowledge a previously received PDSCH.
- **CRC**: Computed locally by the BST after decoding the uplink message — it is *not* transmitted by the UE.

Additionally, an ACK may appear in a PUSCH trace even though it is nominally a data channel. This is called **piggybacking**: the UE embeds the HARQ feedback in the PUSCH transmission instead of sending a separate PUCCH, reducing latency.


### 9.5. Performance

#### 9.5.1. Arrow Buffer

The panel keeps a sliding buffer of at most `MAX_ARROWS` arrows for memory efficiency.
When the limit is reached, the oldest half is dropped:

```rust
const MAX_ARROWS: usize = 100;

if self.arrows.len() >= MAX_ARROWS {
    self.arrows.drain(0..50);  // Remove oldest 50
}
```

#### 9.5.2. Buffer Regeneration on Navigation

Because arrows outside the buffer are discarded, navigating back to an older event
would otherwise show nothing. `on_event_focused` therefore rebuilds the window on demand:

- `buffered_range()` returns the `(min, max)` trace index currently held in `arrows`.
- If the focused index is **before** that range, the arrows were dropped → rebuild.
- If it is **after** the range, a rebuild happens only when a PHY arrow actually exists
  in between (avoids useless rebuilds while stepping through non-PHY traces).
- `rebuild_window(all_events, index)` walks backwards from the focused event until
  `MAX_ARROWS / 2` arrows are collected, then forwards up to `MAX_ARROWS`, recomputes
  the HFNs sequentially (anti-wrap state is reset first) and re-sorts by `(hfn, frame, slot)`.

#### 9.5.3. Event System Integration

The panel implements `EventSubscriber`:
- `on_event_added`: Creates arrow if PHY event matches criteria
- `on_event_focused`: Updates highlight, triggers auto-scroll, and rebuilds the arrow
  buffer if the focused event lies outside it
- `on_events_cleared`: Clears all arrows and resets the HFN tracking state


### 9.7. Files

- `tramex/src/panels/harq_panel.rs` — Panel implementation
- `tramex-tools/src/interface/parser/parser_phy.rs` — PHY parsing with `PHYChannelData`

### 9.8. Usage

1. Load a file containing PHY layer traces
2. Open HARQ panel from Windows menu
3. Navigate through events — panel auto-scrolls to focused PHY event
4. Identify HARQ processes by color
5. Track retransmissions by watching `retx`, `rv_idx` changes
6. Monitor ACK/NACK feedback in PUCCH/PUSCH arrows

---

## 10. AI Explain Feature

#### Implementation Date
2026-03-20

### 10.0. Overview
#### 10.0.1. Problem Solved
- Understanding complex 4G/5G protocol traces requires deep domain knowledge
- Users need quick explanations of what each trace represents without consulting external documentation
- No built-in assistance for interpreting RRC, NAS, NGAP, and other protocol layers

#### 10.0.2. Solution: AI-Powered Trace Explanation
Integrated an AI chatbot feature that sends trace context to Mistral AI (with extensible connector architecture) and displays a concise explanation directly in the Messages panel.

#### 10.0.3. Benefits
- **Instant context**: Get human-readable explanations of any trace with one click
- **Educational**: Learn protocol behavior as you analyze traces
- **Extensible**: Connector trait supports multiple AI providers
- **Secure**: API key loaded from environment or settings, never committed to git

### 10.1. Architecture

#### 10.1.1. AI Connector System (`tramex-tools` crate)

**Trait-based design** for multiple providers:

```rust
pub trait AIConnector: Send {
    fn build_request(&self, trace: &Trace, api_key: &str) -> Result<AIRequest, TramexError>;
    fn parse_response(&self, response_body: &str) -> Result<String, TramexError>;
}
```

**AIProvider enum** with factory function:
```rust
pub enum AIProvider {
    Mistral,
    // Future: OpenAI, Anthropic, etc.
}

pub fn create_connector(provider: &AIProvider) -> Box<dyn AIConnector> {
    match provider {
        AIProvider::Mistral => Box::new(MistralConnector::default()),
    }
}
```

#### 10.1.2. Request/Response Flow

```
User clicks "AI Explain"
    ↓
MessageBox.request_ai_explain()
    ↓
MistralConnector.build_request(trace, api_key)
    ↓
ehttp::fetch() async request
    ↓
poll_promise::Promise polls for response
    ↓
MistralConnector.parse_response()
    ↓
AIExplainStatus::Done(explanation)
    ↓
UI displays explanation in scrollable text area
```

#### 10.1.3. Prompt Engineering

**System prompt** (Mistral `mistral-medium-latest`):
- Concise telecom expert persona
- Structured context format with layer, timestamp, direction, channel, and raw text
- Bullet-point output format
- Key fields identification
- Brief 5-7 sentence summary

**Request structure**:
```rust
AIRequest {
    url: "https://api.mistral.ai/v1/chat/completions",
    headers: {"Authorization": "Bearer {api_key}"},
    body: JSON with system prompt + user context,
}
```

### 10.2. UI Integration

#### 10.2.1. Settings Menu

New **Settings** menu added to top bar (next to Menu, Windows, About):

```
┌─────────────────────────────────────────┐
│ Menu │ Windows │ Settings │ About      │
└─────────────────────────────────────────┘
              ↓
        ┌──────────────────┐
        │ AI Configuration │
        └──────────────────┘
              ↓
        ┌─────────────────────────────┐
        │  AI Configuration             │
        │  ─────────────────────────    │
        │  Provider: [Mistral ▼]        │
        │                               │
        │  API Key: [sk-xxxxxxxxxxxx]   │
        │                               │
        │  [Clear]         [Save]       │
        │                               │
        │  Loaded from env: Yes/No      │
        └─────────────────────────────┘
```

#### 10.2.2. Messages Panel Integration

**AI explain button** appears below "Show full message":

```
┌─────────────────────────────────────────┐
│ Layer: RRC                              │
│ AdditionalInfos(...)                    │
│ [ ] Show full message                   │
│ ─────────────────────────────────────   │
│ 🤖 AI Explain           ✓              │  ← AI section
└─────────────────────────────────────────┘
              ↓ (after clicking)
┌─────────────────────────────────────────┐
│ 🤖 AI Explain          ✓               │
│ ─────────────────────────────────────   │
│ • Message Type: RRCConnectionRequest      │
│ • Direction: Uplink (UE → eNB)          │
│ • Purpose: UE initiates connection      │
│ • Key Fields: initial UE identity,      │
│   establishment cause                   │
│ • Summary: This is the first message    │
│   the UE sends when trying to connect   │
└─────────────────────────────────────────┘
```

#### 10.2.3. State Management

**AIExplainStatus enum**:
```rust
pub enum AIExplainStatus {
    Idle,           // No request made yet
    Loading,        // Request in flight (spinner shown)
    Done(String),   // Successful explanation
    Error(String),  // HTTP or parsing error
}
```

**State transitions**:
- `Idle → Loading`: User clicks button
- `Loading → Done`: Response received successfully
- `Loading → Error`: HTTP error or invalid response
- `Done/Error → Idle`: User navigates to different trace

### 10.3. Configuration

#### 10.3.1. Environment Variable

Set `TRAMEX_AI_API_KEY` before running:
```bash
export TRAMEX_AI_API_KEY="sk-xxxxxxxxxxxxxxxx"
cargo run
```

Or in `.env` file (gitignored):
```
TRAMEX_AI_API_KEY=sk-xxxxxxxxxxxxxxxx
```

#### 10.3.2. Runtime Configuration

Settings are passed from `TramexApp` → `FrontEnd` → `Application` → `EventBus` → all panels:

```rust
// In TramexApp::update()
self.frontend.set_ai_config(&self.ai_settings.api_key, &self.ai_settings.provider);

// EventSubscriber trait method
fn set_ai_config(&mut self, key: &str, provider: &AIProvider) {
    self.ai_api_key = key.to_string();
    self.ai_provider = provider.clone();
}
```

### 10.4. Feature Flag

The AI feature is **enabled by default** via `default = ["websocket", "ai"]` in `tramex/Cargo.toml`.

To build without AI:
```bash
cargo build --no-default-features --features websocket
```

### 10.5. Files Modified

**New Files:**
- `tramex-tools/src/ai/mod.rs` — `AIConnector` trait, types, factory
- `tramex-tools/src/ai/mistral.rs` — `MistralConnector` implementation
- `tramex/src/ai_settings.rs` — `AISettings` with UI and env loading

**Modified Files:**
- `tramex-tools/Cargo.toml` — Added `ai` feature
- `tramex-tools/src/lib.rs` — Registered `ai` module
- `tramex/Cargo.toml` — Added `ai` to default features, `poll-promise` dependency
- `tramex/src/lib.rs` — Registered `ai_settings` module
- `tramex/src/app.rs` — Settings menu, AI config window, config forwarding
- `tramex/src/frontend.rs` — `set_ai_config()` forwarding
- `tramex/src/event_system/event_bus.rs` — `set_ai_config` trait method + forwarding
- `tramex/src/event_system/application.rs` — `set_ai_config()` forwarding
- `tramex/src/panels/panel_message.rs` — AI button, async request, response display
- `.gitignore` — Added `.env`

### 10.6. Future Enhancements

1. **Multiple providers**: OpenAI GPT-4, Anthropic Claude, local LLMs via Ollama
2. **Context history**: Include previous traces in prompt for richer explanations
3. **Custom prompts**: User-defined system prompts for specific use cases
4. **Caching**: Store explanations to avoid duplicate API calls
5. **Offline mode**: Pre-trained model on-device for disconnected operation
6. **Multi-language**: Translated explanations for international users


## 11. Power Panel

### 11.1. Motivation

The gNB PHY layer reports several uplink measurements on PUSCH and PUCCH traces that are useful for diagnosing radio conditions:

- **EPRE** (Energy Per Resource Element): received signal power in dB
- **TA** (Timing Advance): propagation delay compensation in µs
- **CSI** (Channel State Information): feedback from the UE encoded in binary

These values were present in the log but not extracted by the parser or visualized. The Power panel fills this gap by plotting them over time (SFN) so that trends and anomalies are easy to spot.

### 11.2. Parser Changes

The PHY parser (`tramex-tools/src/interface/parser/parser_phy.rs`) was extended:

1. **New struct `UlMeasurements`** with optional `epre: f32`, `ta: f32`, `csi: u32` fields.
2. **`PHYChannelData::Pusch` and `PHYChannelData::Pucch`** now include a `measurements: UlMeasurements` field.
3. **`parse_ul_measurements()`** helper extracts `epre=`, `ta=` and `csi=` from the trace line. `csi` is decoded from binary at parse time (`0101` → `5`).
4. **Tests** updated and a new test added for the sample line `epre=-45.4 ta=0.1 csi=0101`.

### 11.3. Panel Implementation

`tramex/src/panels/power_panel.rs` implements the `EventSubscriber` trait:

| Callback | Behavior |
|----------|----------|
| `on_event_added` | If the trace is PUSCH/PUCCH with at least one measurement, cache it with computed HFN |
| `on_event_focused` | Center the X window on the focused event (or nearest sample for non-PHY events) |
| `on_events_cleared` | Clear the sample cache and reset state |

**Rendering:**
- Three stacked graphs (EPRE, TA, CSI) drawn with the egui painter (no external plot crate).
- Y axis auto-scales to visible data with a minimum span to avoid noise zoom.
- X axis shows frame numbers at frame boundaries; HFN boundaries are drawn with a stronger line.
- Points colored by channel type (PUSCH cyan, PUCCH green), reusing `ResourceType` colors.
- Focused point highlighted with an accent ring; vertical marker across all graphs.
- Hover tooltip shows all measurements plus raw CSI bits; click navigates via `NAVIGATE_REQUEST_ID`.

**HFN handling** reuses the same anti-wrap logic as the HARQ panel: if a new event's frame is more than 512 frames behind the current end, it is assigned to the previous HFN; if it jumps forward by more than 512, the HFN is incremented.

### 11.4. Downlink Channels and SNR (2026-12-11)

- A fourth graph shows the **SNR** (`snr=`).
- **PDSCH and PDCCH** are plotted too. The rule is that a channel is plotted with the values of its **receiver**: the gNB for PUSCH and PUCCH, the UE for PDSCH and PDCCH. The values a Node logs for what it sends are ignored.
- In a merged log, a Merged downlink row is plotted with its `ue_` fields (`ue_epre=`, `ue_snr=`...).

### 11.5. Files Changed

**New Files:**
- `tramex/src/panels/power_panel.rs` — Panel implementation

**Modified Files:**
- `tramex-tools/src/interface/parser/parser_phy.rs` — `UlMeasurements`, `measurements` field, `parse_ul_measurements()`
- `tramex/src/panels/mod.rs` — Registered `power_panel` module
- `tramex/src/panels/harq_panel.rs` — Adjusted match arms for new `measurements` field
- `tramex/src/event_system/integration.rs` — Subscribed `PowerPanel`

---

## 12. Chronograph MAC-RLC-PDCP Panel

### Implementation

Implementation : 09/09/2026, commit 9ed6dc867c34adc032226cda61e30c702aaf4a42

### 12.1. Overview

The MAC-RLC-PDCP chronograph reuses the design principles of the Chronograph RAN panel: chronological arrows, focused and related-event highlighting, bounded history, automatic centering, and event-driven updates. Refer to **7.5. Chronograph Integration** and the Chronograph RAN implementation for those shared principles.

The panel specializes that model for the radio protocol stack:

- It has two lifelines, **UE** and **BST**, with no Core Network lifeline.
- It accepts only **MAC**, **RLC**, and **PDCP** traces.
- **UL** messages flow from UE to BST and **DL** messages flow from BST to UE.
- Labels preserve the layer and full first-line log message; the hover tooltip exposes the full value when the rendered label is truncated.
- Clicking an arrow sends its trace index through `NAVIGATE_REQUEST_ID`.

### 12.2. Shared Click-to-Navigate Contract

Interactive event visualizations do not navigate the event store directly. Chronograph RAN, Chronograph MAC-RLC-PDCP, HARQ, and Power publish a trace index into temporary egui memory using `NAVIGATE_REQUEST_ID`. After drawing panel windows, `FrontEnd` consumes that request and calls `Application::navigate_to`, ensuring every subscriber receives the normal focused-event notification.

### 12.3. Buffer Management (HARQ-style)

Both chronographs reuse the HARQ buffer model so that navigating backwards still works:

- `buffered_range()` returns the trace-index span of the kept arrows.
- On `on_event_added`, when the buffer reaches `max_arrows` the oldest half is drained instead of a single arrow.
- On `on_event_focused`, a rebuild is triggered when the focused index is below the buffer (dropped arrows), above it with missing arrows in between, or when the buffer is empty. `rebuild_window` walks backwards from the focused event until half the buffer is filled, then forwards until it is full — recentered on the focus.
- `set_parameters` applies the configurable limit (`chronograph_max_arrows` / `chronograph_mac_max_arrows`, Settings → Panels).

### 12.4. Layer Filters

Each chronograph keeps a `layer_filter: Option<BTreeSet<String>>` (`None` = all supported layers, persisted). A checkbox row above the timeline toggles each layer (RRC/NAS/NGAP/GTPU for RAN, MAC/RLC/PDCP for MAC). The filter applies to rendering, hover/click and auto-scroll positioning, but not to the underlying buffer — unchecking then rechecking a layer restores its arrows instantly.

### 12.5. Bearer Column (MAC-RLC-PDCP only)

The window is split with `egui::Panel::right(...).show_inside` (bearer column, resizable) + `CentralPanel::default().show_inside` (timeline) so the timeline keeps the full height. The right column reuses the `make_label` style of the Bearer Status panel and lists the channels used by the focused arrow:

- **RLC / PDCP**: the `SRBx`/`DRBx` token is read directly from the first text line.
- **MAC**: each `LCID:N` token is mapped — `1→SRB0, 2→SRB1, 3→SRB2, 4→SRB3, 5→DRB1, 6→DRB2, 7→DRB3` (`0` ignored) — and deduplicated, so a multi-SDU MAC trace lights several channels at once.

Hover/click detection uses `response.hover_pos()` (layer-aware) so tooltips and clicks never trigger while the pointer is outside the panel or above a covering window.

---

## 13. GTPU Tunnel Panel

### Implementation

Implementation : 23/10/2026

### 13.1. Motivation

GTPU traces carry the user-plane tunnel parameters between the base station and the core network, but the parser only extracted the direction, the GTP-U peer and the message type. The TEID, the QFI and the encapsulated flow were only visible in the raw text. The GTPU Tunnel panel extracts and displays them for each direction of the tunnel.

Example trace:

```
13:20:45.574 [GTPU] TO 127.0.1.100:2152 G-PDU TEID=0x5315caa3 QFI=1 SDU_len=1452: IP/TCP 192.168.3.2:51158 > 172.217.18.202:443
```

### 13.2. Parser Changes

The GTPU parser (`tramex-tools/src/interface/parser/parser_gtpu.rs`) was extended:

1. **`GTPUInfos`** gained the optional fields `teid: u32`, `qfi: u8`, `sdu_len: u32`, `src_addr` and `dst_addr`, and now derives `Default`.
2. **`parse_payload()`** is shared by the file path (`FileParser::parse_additional_infos`) and the WebSocket path (`LayerParser::parse_layer`). It splits the payload on the first `": "`:
   - the GTPU header (`G-PDU TEID=0x... QFI=... SDU_len=...`) gives the message type and the `KEY=VALUE` fields (TEID is decoded from hexadecimal);
   - the encapsulated part (`IP/TCP src > dst`) gives the source/destination addresses. IPv6 addresses and addresses without port (ICMP) are kept as-is.
3. **Helpers** `remote_addr()` and `ue_addr()` resolve the sides of the inner flow from the direction: for `TO` (uplink) the remote endpoint is the destination, for `FROM` (downlink) it is the source.
4. **Tests** cover the uplink IPv4/TCP sample, a downlink IPv6/ICMPv6 sample, the WebSocket `parse_layer` path and a message without encapsulated payload.

### 13.3. Panel Implementation

`tramex/src/panels/gtpu_tunnel.rs` implements the `EventSubscriber` trait and belongs to the **NAS** panel group (GTPU is already among the layers enabled by this group).

| Callback | Behavior |
|----------|----------|
| `on_event_added` | For GTPU traces, update the arrow keyed by (direction, TEID), or insert a new one if the TEID is unknown |
| `on_event_focused` | Same update, then mark the trace's tunnel as current |
| `on_events_cleared` | Reset the panel state |

**Tunnel model:**
- Arrows are stored in `tunnels: Vec<TunnelArrow>`, one per `TunnelKey = (uplink, TEID)`, so a new tunnel adds an arrow instead of replacing the previous one.
- Each arrow keeps `first_index` (used to order arrows by first appearance, stable when events are re-added after a filter change) and `last_index` with the infos of the latest message (QFI shown, click target).

**Rendering:**
- Two lifelines: **BST** on the left and **UPF** on the right, with the GTP-U peer (`connection_info`) under the UPF label, taken from the focused tunnel or the most recent one.
- One row per tunnel arrow: **UL** (BST → UPF) or **DL** (UPF → BST), labeled with its TEID and QFI. The diagram height grows with the number of tunnels inside a vertical scroll area.
- The arrow of the focused tunnel uses `ArrowColors::CURRENT`; clicking an arrow navigates to its latest trace through `NAVIGATE_REQUEST_ID`.

### 13.4. Files Changed

**New Files:**
- `tramex/src/panels/gtpu_tunnel.rs` — Panel implementation

**Modified Files:**
- `tramex-tools/src/interface/parser/parser_gtpu.rs` — New `GTPUInfos` fields, `parse_payload()`, `remote_addr()` / `ue_addr()`, tests
- `tramex/src/panels/mod.rs` — Registered `gtpu_tunnel` module
- `tramex/src/event_system/integration.rs` — Subscribed `GtpuTunnel`

---

## 14. Bearer Status Panel

### Implementation

Implementation : 23/10/2026

### 14.1. Overview

The Bearer Status panel (`tramex/src/panels/bearer_status.rs`, **RRC** group) shows the signaling (SRB) and traffic (DRB) radio bearers of the BST as two state machines. Since 2026-12-09 the state machines live in the `bearers` section of the `CellState` (see section 6.10); the panel only displays them:

- `BearerSection::apply` (`tramex-tools/src/interface/cell_state/bearers.rs`) advances the running state on each added event and records it in a `History<Bearers>` when a message affects the bearers.
- `refresh_display` is the single writer of the displayed state: it looks up `history.at(focused_index)`, so navigating backward restores the right state.
- The BASE STATION / USER EQUIPMENT arrows light up only when the focused message is itself a state change (`history.changed_at(index)`).

### 14.2. Transitions

Transitions are declared in the `TRANSITIONS` table (`BearerTransition { messages, list, identity_field, identity, target }`). A transition applies when the RRC message matches and the ASN.1 block `list { ... }` of the trace text contains `identity_field N`:

| Message | Path | Target |
|---------|------|--------|
| RRC setup | `radioBearerConfig > srb-ToAddModList > srb-Identity 1` | SRB1 |
| RRC reconfiguration | `radioBearerConfig > srb-ToAddModList > srb-Identity 2` | SRB2 |
| RRC reconfiguration | `radioBearerConfig > drb-ToAddModList > drb-Identity 1` | DRB1 |

- `RRC setup` / `RRC connection setup` reset both bearers before applying the table (a new connection only has SRB1).
- `RRC release` / `RRC connection release` reset both bearers.
- `identities_in_list` tracks the brace depth of the list block and only accepts `field N` (not `field: N`), so `servedRadioBearer srb-Identity: 1` in the cell group config is ignored.
- **SRB3, DRB2 and DRB3** have no transition yet (no sample message): placeholders with the expected format are left as `TODO` comments in `TRANSITIONS`.

### 14.3. Files Changed

**New Files:**
- `tramex/src/panels/bearer_status.rs` — Panel implementation
- `tramex-tools/src/interface/cell_state/bearers.rs` — State machine, transitions and tests (moved from the panel)

**Modified Files:**
- `tramex/src/panels/mod.rs` — Registered `bearer_status` module
- `tramex/src/event_system/integration.rs` — Subscribed `BearerStatusPanel`

---

## 15. Merged Logs

### Implementation

2026-12-11 : `tramex-merge` library and command line, merged-log reader, merged rows in the panels
2026-12-15 : Merge window in the application

### 15.1. Overview

The same session is often logged by several Nodes: the gNB, the UE and the core (MME/AMF). `tramex-merge` combines these Captures into one log that Tramex opens like any other. The gNB Capture is the **Backbone**: it is the only required one, and its order is kept. The UE and core Captures are optional, independently of each other.

The terms are defined in `GLOSSARY.md`, the file format in [Log File Format](./amarisoft-resources/log_file_format.md#tramex-merged-log), and the usage in the [User Guide](./user_guide.md#merging-ue-gnb-and-core-captures).

### 15.2. Merger (`tramex-merge`)

The crate is a library (`merge(ue, gnb, mme, &MergeOptions) -> Result<MergeOutput, MergeError>`) that works on text only, with a thin command line on top. The application calls the same function.

1. **Cell check**: the gNB header must describe its cell (PCI, ARFCN, numerology 0 or 1). A UE header that describes another cell stops the merge.
2. **Clock offset** (`offset.rs`): estimated from the rows both Nodes logged (PHY rows for the UE, NGAP PDUs for the core). It is accepted only if one 10 ms cluster holds more than half of the candidates, covers enough distinct occasions and has no serious rival. Otherwise the merge stops and asks for the offset.
3. **Anchors**: pairs of rows recording the same event.
   - PHY (`phy.rs`): PDSCH, PUSCH, PDCCH, PUCCH and PRACH with the same slot, RNTI and identity fields (PRBs, symbols, HARQ process...), at most 10 ms apart. CRC, ACK and power are observations and are not compared.
   - NGAP (`ngap.rs`): same payload, at most 20 ms apart.
   - An ambiguous pair is left unmerged.
4. **Output**: an Anchor becomes one **Merged row**, the gNB row plus the fields of the other Node (`ue_line=`, `ue_<key>=`, `mme_line=`...). The other UE and core rows are placed by corrected time between the Anchors around them, in their own Capture order. PHY rows get `hfn=`, the SFN epoch.

### 15.3. Reading a Merged Log (`interface_file/merged.rs`)

The first line (`# TRAMEX-MERGED 1`) identifies a merged log. The prefix of each row is removed before parsing and kept in `Trace::merged` (`MergedContext`: Node, original line, counterpart, other fields), so the layer parsers are unchanged. A merged log is read in one batch.

`Trace::node()` gives the Node that logged a row, and `Trace::is_backbone()` is true for gNB rows and for every row of a regular log.

### 15.4. Merged Rows in the Application

- Association: per Node (section 7.4.4).
- `CellState`: gNB rows only, except the PDCCH section (section 6.10).
- HARQ, Resource Blocks and Power panels place rows with the `hfn` of the merger instead of tracking it. A HARQ arrow also shows the UE's ACK bits when they differ, and its CRC verdict.
- Chronographs read `TO` / `FROM` from the Node that logged the row, and draw one arrow per Merged row.

### 15.5. Merge Window (`merge_window.rs`)

The **Merge** button of the menu bar is always available: no source needs to be open.

- One `CaptureSlot` per input: chosen file, file dialog in progress, read error, and offset field for the UE and the core. An empty offset is estimated. An offset typed for a Capture that is not chosen is ignored.
- The **Merge** button only needs the gNB Capture. Changing an input drops the previous result.
- File dialogs, the merge and the save run in a `Promise`: on a thread in the native version. The web version has no thread, so the page freezes while it merges.
- The window shows the `MergeReport`, the same as the command line prints. For `NoClockOffset`, the message asks to fill the offset field instead of naming the command line option.
- **Open in Tramex** gives the merged text to `FrontEnd::open_file`, which closes the current source and hands a `FileHandler` already holding the file to the normal loading path. Nothing is written to disk.
- **Save as…** writes the merged log. Unlike the command line, which never overwrites a file, it relies on the confirmation of the system's save dialog.

### 15.6. Files Changed

**New Files:**
- `tramex-merge/` - Merger library and command line
- `tramex-tools/src/interface/interface_file/merged.rs` - Marker, prefixes, `MergedContext`
- `tramex/src/merge_window.rs` - Merge window
- `tramex/src/state_window.rs` - Capture info window (section 3.6)

**Modified Files:**
- `tramex-tools/src/data.rs` - `Trace::merged`, `node()`, `is_backbone()`
- `tramex/src/app.rs`, `tramex/src/frontend.rs` - Menu bar, `open_file`
- `tramex/src/handlers/handler_file.rs` - `FileHandler::with_file`
- `tramex/src/panels/{harq_panel,power_panel,resources_blocks,chronograph,chronograph_mac,panel_message}.rs` - Merged rows
