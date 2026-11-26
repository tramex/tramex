//! WebSocket data source implementation

use super::data_source::{DataSource, DataSourceType};
use std::any::Any;
use tramex_tools::data::Data;
use tramex_tools::data::Trace;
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
    fn poll(&mut self) -> Result<Vec<Trace>, Vec<TramexError>> {
        // Try to receive any incoming messages. On error, the traces that did
        // parse stay in temp_data and are returned by the next poll instead of
        // being dropped with the whole response.
        self.connection.try_recv(&mut self.temp_data)?;

        // Extract and return the events
        Ok(std::mem::take(&mut self.temp_data.events))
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
