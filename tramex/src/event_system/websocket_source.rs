//! WebSocket data source implementation

use super::data_source::{DataSource, DataSourceType, PollBatch};
use std::any::Any;
use tramex_tools::data::Data;
use tramex_tools::errors::{ErrorCode, TramexError};
use tramex_tools::interface::interface_types::InterfaceTrait;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::parse_config::FileMetadata;
use tramex_tools::interface::websocket::ws_connection::WsConnection;
use tramex_tools::tramex_error;

/// WebSocket data source
pub struct WebSocketSource {
    /// WebSocket connection
    connection: WsConnection,

    /// URL of the WebSocket server
    url: String,
    /// Whether connection is established
    connected: bool,
    /// Auto-loading enabled
    #[allow(dead_code)]
    auto_loading: bool,
    /// Temporary data holder for parsing
    temp_data: Data,
}

impl WebSocketSource {
    /// Create a new WebSocket source from an existing connection
    pub fn new(url: String, connection: WsConnection) -> Self {
        Self {
            connection,
            url,
            connected: true,
            auto_loading: true,
            temp_data: Data::default(),
        }
    }

    /// Connect to WebSocket server
    ///
    /// # Errors
    ///
    /// Fails on connect failure
    pub fn connect(url: String, wakeup: impl Fn() + Send + Sync + 'static) -> Result<Self, Vec<TramexError>> {
        match WsConnection::connect(&url, wakeup) {
            Ok((ws_sender, ws_receiver)) => {
                let connection = WsConnection::new(ws_sender, ws_receiver);
                Ok(Self::new(url, connection))
            }
            Err(error_msg) => {
                let error = tramex_error!(error_msg, ErrorCode::WebSocketFailedToConnect);
                Err(vec![error])
            }
        }
    }

    /// Get the underlying connection
    pub fn connection(&self) -> &WsConnection {
        &self.connection
    }

    /// Get mutable connection
    pub fn connection_mut(&mut self) -> &mut WsConnection {
        &mut self.connection
    }
}

impl DataSource for WebSocketSource {
    fn poll(&mut self) -> PollBatch {
        let errors = self.connection.try_recv(&mut self.temp_data).err().unwrap_or_default();
        PollBatch {
            events: std::mem::take(&mut self.temp_data.events),
            errors,
        }
    }

    fn request_more(&mut self, layers: &Layers) -> Result<(), Vec<TramexError>> {
        // Send log_get request if not already waiting
        if self.connection.should_request_more() {
            self.connection.get_more_data(layers.clone(), &mut self.temp_data)?;
        }
        Ok(())
    }

    fn is_auto_loading(&self) -> bool {
        self.connection.auto_loading
    }

    fn toggle_auto_loading(&mut self) {
        self.connection.auto_loading = !self.connection.auto_loading;
        let status = if self.connection.auto_loading {
            "▶ Resumed"
        } else {
            "⏸ Paused"
        };
        log::info!("WebSocketSource: Auto-loading {}", status);
    }

    fn has_more(&self) -> bool {
        // WebSocket is a stream, always has potential for more data
        self.connected
    }

    fn progress(&self) -> Option<f32> {
        // WebSocket has no concept of progress
        None
    }

    fn source_type(&self) -> DataSourceType {
        DataSourceType::WebSocket {
            url: self.url.clone(),
            connected: self.connected,
        }
    }

    fn metadata(&self) -> Option<&FileMetadata> {
        // Return metadata if headers have been received and parsed
        if self.connection.headers_received {
            Some(&self.temp_data.metadata)
        } else {
            None
        }
    }

    fn apply_parameters(&mut self, params: &crate::parameters::Parameters) {
        self.connection.asking_size_max = params.ws_request_max_size;
        self.connection.history_hours = params.ws_history_hours;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #![allow(clippy::missing_panics_doc)]

    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::Value;
    use tungstenite::{Message, accept};

    use super::*;
    use crate::event_system::Application;

    #[test]
    fn update_keeps_valid_traces_and_reports_the_error_from_a_mixed_websocket_batch() {
        #[cfg(feature = "tokio")]
        let runtime = tokio::runtime::Runtime::new().expect("start Tokio runtime");
        #[cfg(feature = "tokio")]
        let _runtime_guard = runtime.enter();

        let mut response: Value =
            serde_json::from_str(include_str!("../../../tramex-tools/tests/ws_response.json")).expect("load fixture");
        let phy = response["logs"][0].clone();
        let rrc = response["logs"][3].clone();
        let mut incomplete_rrc = rrc.clone();
        incomplete_rrc["data"] = serde_json::json!([]);
        response["logs"] = serde_json::json!([phy, incomplete_rrc, rrc]);

        let timeout = Duration::from_secs(5);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test WebSocket server");
        let url = format!("ws://{}", listener.local_addr().expect("get test server address"));
        let (finished, keep_open) = mpsc::channel();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept test client");
            stream.set_read_timeout(Some(timeout)).expect("set read timeout");
            stream.set_write_timeout(Some(timeout)).expect("set write timeout");
            let mut socket = accept(stream).expect("perform WebSocket handshake");
            socket.send(Message::Text(response.to_string())).expect("send mixed batch");
            // Keep the connection open so a close event cannot be confused with the decoding error.
            keep_open.recv_timeout(timeout).expect("client consumes mixed batch");
        });

        let mut source = WebSocketSource::connect(url, || {}).expect("connect test WebSocket source");
        source.toggle_auto_loading();
        let mut app = Application::new();
        app.set_data_source(Box::new(source));

        let deadline = Instant::now() + timeout;
        let errors = loop {
            if let Err(errors) = app.update() {
                break errors;
            }
            assert!(Instant::now() < deadline, "no decoding error received from test server");
            thread::sleep(Duration::from_millis(10));
        };

        assert_eq!(errors.len(), 1);
        let timestamps: Vec<_> = app.events().iter().map(|trace| trace.timestamp).collect();
        assert_eq!(timestamps, [1_785_487_689_385, 1_785_489_499_513]);
        assert!(matches!(errors[0].get_code(), ErrorCode::WebSocketErrorDecodingMessage));
        assert!(errors[0].message.contains("RRC: empty data lines"));
        assert!(app.update().is_ok());
        assert_eq!(app.event_count(), 2);

        finished.send(()).expect("release test server");
        server.join().expect("join test server");
    }
}
