//! WsConnection struct
use core::fmt::{Debug, Formatter};
use ewebsock::{WsEvent, WsMessage, WsReceiver, WsSender};
use std::vec;

use crate::interface::interface_types::InterfaceTrait;
use crate::interface::types::BaseMessage;
use crate::tramex_error;
use crate::{
    data::{Data, Trace},
    errors::TramexError,
};

use crate::interface::onelog::OneLog;
use crate::interface::{layer::Layer, layer::Layers, log_get::LogGet, parse_config::FileMetadata, types::RawWebSocketLog};

/// Default maximum number of events requested per `log_get` request
pub const DEFAULT_ASKING_SIZE_MAX: u64 = 1024;

/// Default number of hours back the server is asked for logs
pub const DEFAULT_HISTORY_HOURS: i64 = 12;

/// WsConnection struct
pub struct WsConnection {
    /// WebSocket sender
    pub ws_sender: WsSender,

    /// WebSocket receiver
    pub ws_receiver: WsReceiver,

    /// Message ID
    pub msg_id: u64,

    /// Connecting flag
    pub connecting: bool,

    /// Asking size max
    pub asking_size_max: u64,

    /// How many hours back the server is asked for logs
    pub history_hours: i64,

    /// Available flag
    pub available: bool,

    /// Name of the receiver
    pub name: String,

    /// Auto-loading flag - when true, automatically requests more data
    pub auto_loading: bool,

    /// Waiting for response flag - true when a request has been sent and we're waiting for the response
    pub waiting_for_response: bool,

    /// Whether we have already requested and received headers (only need them once)
    pub headers_received: bool,
}

impl WsConnection {
    /// Return all currently available traces and append any diagnostics from their responses.
    pub fn poll(&mut self, data: &mut Data, errors: &mut Vec<TramexError>) -> Vec<Trace> {
        if let Err(mut diagnostics) = self.try_recv(data) {
            errors.append(&mut diagnostics);
        }
        std::mem::take(&mut data.events)
    }

    /// Create a new WsConnection
    pub fn new(ws_sender: WsSender, ws_receiver: WsReceiver) -> Self {
        log::info!("🔌 WsConnection::new() - creating connection (connecting=true, available=false)");
        Self {
            ws_sender,
            ws_receiver,
            msg_id: 1,
            connecting: true,
            asking_size_max: DEFAULT_ASKING_SIZE_MAX,
            history_hours: DEFAULT_HISTORY_HOURS,
            available: false, // Start as unavailable until WsEvent::Opened is received
            name: "".to_string(),
            auto_loading: true, // Auto-loading enabled by default
            waiting_for_response: false,
            headers_received: false,
        }
    }

    /// Connect to a WebSocket
    /// # Errors
    /// Return an error as String if the connection failed - see [`ewebsock::connect_with_wakeup`] for more details
    pub fn connect(url: &str, wakeup: impl Fn() + Send + Sync + 'static) -> Result<(WsSender, WsReceiver), String> {
        let options = ewebsock::Options {
            #[cfg(not(target_arch = "wasm32"))]
            additional_headers: vec![("Origin".to_string(), "tramex".to_string())],
            ..Default::default()
        };
        ewebsock::connect_with_wakeup(url, options, wakeup)
    }

    /// Try to close the ws
    /// # Errors
    /// Return an error if its fail see [`ewebsock::WsSender::close`] for more details
    pub fn close_impl(&mut self) -> Result<(), TramexError> {
        self.ws_sender.close();
        Ok(())
    }
}

impl InterfaceTrait for WsConnection {
    fn get_more_data(&mut self, layer_list: Layers, _data: &mut Data) -> Result<(), Vec<TramexError>> {
        // Don't send request if already waiting for a response
        if self.waiting_for_response {
            return Ok(());
        }

        let msg = LogGet::new(self.msg_id, layer_list, self.asking_size_max, self.history_hours);
        // Request headers on the first request to get FileMetadata (technology, pci, etc.)
        let msg = if !self.headers_received { msg.with_headers() } else { msg };
        log::debug!("📤 Sending log_get request #{}", self.msg_id);
        match serde_json::to_string(&msg) {
            Ok(msg_stringed) => {
                log::debug!("📤 JSON payload: {}", msg_stringed);
                self.ws_sender.send(WsMessage::Text(msg_stringed));
                self.msg_id += 1;
                self.waiting_for_response = true;
                log::debug!("⏳ Waiting for response...");
            }
            Err(err) => {
                log::error!("Error encoding message: {err:?}");
                return Err(vec![tramex_error!(
                    err.to_string(),
                    crate::errors::ErrorCode::WebSocketErrorEncodingMessage
                )]);
            }
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), TramexError> {
        self.close_impl()
    }

    fn supports_preloading(&self) -> bool {
        false // WebSocket cannot preload - server controls data
    }

    fn get_total_event_count(&self) -> Option<usize> {
        None // Unknown for WebSocket
    }

    fn is_fully_read(&self) -> bool {
        !self.available // If connection is closed, we're done
    }
}

impl WsConnection {
    /// Check if we should send a new request
    /// Returns true if auto-loading is enabled and not currently waiting for a response
    /// The server-side timeout and allow_empty=false handle the timing automatically
    pub fn should_request_more(&self) -> bool {
        self.auto_loading && !self.waiting_for_response
    }

    /// Handle a text message received on the WebSocket.
    ///
    /// A `log_get` response is decoded per log so that one malformed log does
    /// not discard the whole response; other messages fall back to the
    /// `BaseMessage` decoding.
    /// # Errors
    /// Returns the aggregated decoding / extraction errors, if any.
    fn handle_text(&mut self, event_text: &str, data: &mut Data) -> Result<(), Vec<TramexError>> {
        let envelope = serde_json::from_str::<RawWebSocketLog>(event_text);

        if let Ok(ref decoded_data) = envelope
            && decoded_data.message == "log_get"
        {
            log::debug!("✅ Received log_get response with {} logs", decoded_data.logs.len());

            // Mark that we received the response - ready for next request
            self.waiting_for_response = false;

            // Extract FileMetadata from top-level headers if present (first request only)
            if !self.headers_received
                && let Some(ref headers) = decoded_data.headers
            {
                data.metadata = FileMetadata::parse_from_lines(headers);
                log::info!(
                    "📋 Parsed WebSocket metadata: technology={:?}, pci={:?}, mode={:?}",
                    data.metadata.technology,
                    data.metadata.pci,
                    data.metadata.mode
                );
                self.headers_received = true;
            }

            return process_log_values(&decoded_data.logs, data);
        }

        // Not a log response: try the BaseMessage decoding
        match serde_json::from_str::<BaseMessage>(event_text) {
            Ok(decoded_data) => {
                if decoded_data.message == "ready" {
                    log::debug!("✅ Received 'ready' message from server: {}", decoded_data.name);
                    log::debug!("💡 Server is ready. You need to click 'Load More' or enable auto-loading to request logs.");
                }
                log::debug!("📥 Received BaseMessage: {}", preview(&format!("{decoded_data:?}"), 300));
                self.name = decoded_data.name;
                Ok(())
            }
            Err(_err) => {
                // Report the envelope decoding error: it is the meaningful one
                // (e.g. why a log could not be decoded), not BaseMessage's.
                let msg = fallback_message(&envelope);
                log::error!("Error decoding message: {msg}");
                log::error!("Message ({} bytes): {}", event_text.len(), preview(event_text, 300));
                Err(vec![tramex_error!(
                    msg,
                    crate::errors::ErrorCode::WebSocketErrorDecodingMessage
                )])
            }
        }
    }

    /// Try to receive data
    /// # Errors
    /// Return an error if the data is not received correctly
    pub fn try_recv(&mut self, data: &mut Data) -> Result<(), Vec<TramexError>> {
        let mut errors = Vec::new();
        while let Some(event) = self.ws_receiver.try_recv() {
            log::debug!(
                "🔵 WsConnection::try_recv() - event received, current state: connecting={}, available={}",
                self.connecting,
                self.available
            );
            match event {
                WsEvent::Message(msg) => {
                    // Only set available=true if we've already opened (connecting=false)
                    // This handles the case where messages arrive before the Opened event
                    if !self.connecting {
                        self.available = true;
                    }
                    match msg {
                        WsMessage::Text(event_text) => {
                            if let Err(mut diagnostics) = self.handle_text(&event_text, data) {
                                errors.append(&mut diagnostics);
                            }
                        }
                        WsMessage::Unknown(str_error) => {
                            log::error!("Unknown message: {}", preview(&str_error, 300));
                            errors.push(tramex_error!(
                                str_error,
                                crate::errors::ErrorCode::WebSocketUnknownMessageReceived
                            ));
                        }
                        WsMessage::Binary(bin) => {
                            log::error!("Unknown binary message ({} bytes)", bin.len());
                            errors.push(tramex_error!(
                                format!("Unknown binary message: {} bytes", bin.len()),
                                crate::errors::ErrorCode::WebSocketUnknownBinaryMessageReceived
                            ));
                        }
                        _ => {
                            log::debug!("Received Ping-Pong")
                        }
                    }
                }
                WsEvent::Opened => {
                    log::info!("✅ WsEvent::Opened - connection established! Setting connecting=false, available=true");
                    self.connecting = false;
                    self.available = true;
                }
                WsEvent::Closed => {
                    log::warn!("⚠️ WsEvent::Closed - connection closed. Setting connecting=false, available=false");
                    self.available = false;
                    self.connecting = false;
                    errors.push(tramex_error!(
                        "WebSocket closed".to_string(),
                        crate::errors::ErrorCode::WebSocketClosed
                    ));
                    break;
                }
                WsEvent::Error(str_err) => {
                    log::error!(
                        "❌ WsEvent::Error - connection failed: {}. Setting connecting=false, available=false",
                        str_err
                    );
                    self.available = false;
                    self.connecting = false;
                    errors.push(tramex_error!(str_err, crate::errors::ErrorCode::WebSocketError));
                    break;
                }
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors) }
    }
}

impl Debug for WsConnection {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Interface")
            .field("ws_sender", &"Box<WsSender>")
            .field("ws_receiver", &"Box<WsReceiver>")
            .field("connecting", &self.connecting)
            .finish()
    }
}

impl Drop for WsConnection {
    fn drop(&mut self) {
        log::debug!("Cleaning WsConnection");
        self.ws_sender.close()
    }
}

/// Error message reported when a text message is neither a `log_get`
/// response nor a `BaseMessage`: the envelope decoding error (meaningful),
/// never BaseMessage's "missing field `name`".
fn fallback_message(envelope: &Result<RawWebSocketLog, serde_json::Error>) -> String {
    match envelope {
        Err(err) => err.to_string(),
        Ok(decoded_data) => format!("Unexpected message '{}'", decoded_data.message),
    }
}

/// Truncate `s` to at most `max` characters, on a char boundary, appending an
/// ellipsis when truncated. Used everywhere a raw message could flood the log.
fn preview(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut truncated: String = s.chars().take(max).collect();
    truncated.push('…');
    truncated
}

/// Decode and extract the logs of a `log_get` response, one value at a time.
///
/// Each value is decoded as a [`OneLog`]: failures are collected into a single
/// aggregated error (`"{n} of {total} logs could not be decoded, first: …"`),
/// `extract_data` errors are kept individually unless there are more than 5,
/// in which case they are collapsed into one error. Successfully extracted
/// traces are pushed to `data.events` before any error is returned.
///
/// # Errors
/// Returns the decoding and/or extraction errors once every log has been
/// processed.
fn process_log_values(logs: &[serde_json::Value], data: &mut Data) -> Result<(), Vec<TramexError>> {
    let total = logs.len();
    let mut errors = vec![];
    let mut decode_failures: Vec<String> = vec![];

    for (position, value) in logs.iter().enumerate() {
        match serde_json::from_value::<OneLog>(value.clone()) {
            Ok(one_log) => {
                // Skip NR band combinations logs
                if Layer::RRC == one_log.layer && one_log.data.iter().any(|line| line.contains("NR band combinations")) {
                    log::debug!("Skipping NR band combinations log");
                    continue;
                }
                match one_log.extract_data() {
                    Ok(trace) => {
                        data.events.push(trace);
                    }
                    Err(err) => {
                        log::error!("Error while extracting data: {err:?}");
                        errors.push(err);
                    }
                }
            }
            Err(err) => {
                let idx = value.get("idx").and_then(|v| v.as_u64());
                let layer = value.get("layer").and_then(|v| v.as_str()).unwrap_or("?");
                let description = format!(
                    "idx={} layer={}: {}",
                    idx.map(|i| i.to_string()).unwrap_or_else(|| "?".to_string()),
                    layer,
                    err
                );
                log::warn!(
                    "Could not decode log {}/{}: {} | excerpt: {}",
                    position + 1,
                    total,
                    description,
                    preview(&value.to_string(), 200)
                );
                decode_failures.push(description);
            }
        }
    }

    // Collapse a flood of extraction errors into a single one
    if errors.len() > 5 {
        let collapsed = tramex_error!(
            format!("{} logs could not be parsed, first: {}", errors.len(), errors[0].message),
            errors[0].get_code()
        );
        errors = vec![collapsed];
    }

    if !decode_failures.is_empty() {
        errors.push(tramex_error!(
            format!(
                "{} of {} logs could not be decoded, first: {}",
                decode_failures.len(),
                total,
                decode_failures[0]
            ),
            crate::errors::ErrorCode::WebSocketErrorDecodingMessage
        ));
    }

    if !errors.is_empty() { Err(errors) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;

    /// Valid PHY log matching the ws_response.json fixture shape
    const VALID_PHY: &str = r#"{
        "data": ["ss_id=2 cce_index=12 al=2 dci=0_1 k2=4"],
        "src": "ENB",
        "idx": 141111,
        "level": 4,
        "timestamp": 1785487689385,
        "layer": "PHY",
        "dir": "DL",
        "ue_id": 153,
        "cell": 1,
        "rnti": 18073,
        "frame": 46,
        "slot": 15,
        "channel": "PDCCH"
    }"#;

    /// Valid MAC log matching the ws_response.json fixture shape
    const VALID_MAC: &str = r#"{
        "data": ["TAG:0 ta=31 PAD:len=57 "],
        "src": "ENB",
        "idx": 141725,
        "level": 4,
        "timestamp": 1785489496003,
        "layer": "MAC",
        "dir": "DL",
        "ue_id": 154,
        "cell": 1
    }"#;

    fn make_response(logs_json: &str) -> serde_json::Value {
        let text = format!(r#"{{"message": "log_get", "message_id": 42, "logs": [{logs_json}]}}"#);
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn one_bad_log_does_not_drop_the_response() {
        // Middle log has a layer value SourceLog cannot decode: "src": "UE"
        // is not an ENB/MME variant — this is what breaks real UE exports.
        let bad = r#"{"data": ["x"], "src": "UNKNOWN", "idx": 7, "timestamp": 1, "layer": "RRC"}"#;
        let logs = format!("{VALID_PHY}, {bad}, {VALID_MAC}");
        let envelope = make_response(&logs);
        let values = envelope["logs"].as_array().unwrap();

        let mut data = Data::default();
        let result = process_log_values(values, &mut data);

        assert_eq!(data.events.len(), 2);
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("1 of 3"));
        assert!(errors[0].message.contains("idx=7"));
    }

    #[cfg(all(not(feature = "tokio"), not(target_arch = "wasm32")))]
    #[test]
    fn consecutive_mixed_responses_deliver_valid_traces_and_diagnostics() {
        use std::ops::ControlFlow;

        // The sender fails URL parsing on its own callback. Incoming frames use the test receiver.
        let sender = ewebsock::ws_connect(
            "invalid URL".into(),
            Default::default(),
            Box::new(|_| ControlFlow::Continue(())),
        )
        .unwrap();
        let (receiver, enqueue) = WsReceiver::new();
        let mut connection = WsConnection::new(sender, receiver);
        let bad = r#"{"data": ["x"], "src": "UNKNOWN", "idx": 7, "timestamp": 1, "layer": "RRC"}"#;
        for valid in [VALID_MAC, VALID_PHY] {
            let response = make_response(&format!("{valid}, {bad}"));
            assert!(enqueue(WsEvent::Message(WsMessage::Text(response.to_string()))).is_continue());
        }

        let mut data = Data::default();
        let mut errors = Vec::new();
        let traces = connection.poll(&mut data, &mut errors);
        assert_eq!(errors.len(), 2);
        assert_eq!(
            traces.iter().map(|trace| trace.layer.clone()).collect::<Vec<_>>(),
            [Layer::MAC, Layer::PHY]
        );
        assert!(connection.poll(&mut data, &mut errors).is_empty());
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn non_log_text_reports_envelope_error_not_basemessage() {
        // Garbage JSON object: fails both RawWebSocketLog and BaseMessage.
        // The reported error must be the envelope one — the old code reported
        // "missing field `name`" which was BaseMessage's error.
        let envelope = serde_json::from_str::<RawWebSocketLog>(r#"{"not": "a log response"}"#);
        let msg = fallback_message(&envelope);
        assert!(!msg.contains("`name`"), "unexpected BaseMessage error: {msg}");
        assert!(msg.contains("`message`"), "expected envelope error: {msg}");
    }

    #[test]
    fn envelope_decodes_without_time_and_utc() {
        let envelope = serde_json::from_str::<RawWebSocketLog>(r#"{"message": "log_get", "logs": []}"#).unwrap();
        assert_eq!(envelope.message, "log_get");
        assert!(envelope.logs.is_empty());
        assert_eq!(envelope.time, 0.0);
    }

    #[test]
    fn preview_truncates_on_char_boundary() {
        let s = "ééééé"; // 5 chars, 10 bytes
        let truncated = preview(&s.repeat(60), 200);
        assert_eq!(truncated.chars().count(), 201); // 200 chars + ellipsis
        // A short string is returned unchanged
        assert_eq!(preview("abc", 300), "abc");
    }
}
