//! Application controller - orchestrates the event system

use super::{DataSource, EventBus, EventContext, EventStore, EventSubscriber};
use tramex_tools::errors::{ErrorCode, TramexError};
use tramex_tools::interface::association::AssociationRules;
use tramex_tools::interface::cell_state::CellState;
use tramex_tools::interface::layer::Layers;
use tramex_tools::interface::parse_config::FileMetadata;

/// Main application controller that ties together the event system
pub struct Application {
    /// Event store - owns all events
    event_store: EventStore,

    /// Event bus - coordinates notifications
    event_bus: EventBus,

    /// Data source (File, WebSocket, etc.)
    data_source: Option<Box<dyn DataSource>>,

    /// Layer filters
    layers: Layers,

    /// File metadata (technology, version, etc.)
    metadata: FileMetadata,

    /// Cell / UE configuration in force at the last processed event
    cell_state: CellState,

    /// Association rules for computing trace relationships
    association_rules: AssociationRules,

    /// Runtime parameters forwarded to subscribers and data sources
    parameters: crate::parameters::Parameters,
}

impl Application {
    /// Create a new application
    pub fn new() -> Self {
        Self {
            event_store: EventStore::new(),
            event_bus: EventBus::new(),
            data_source: None,
            layers: Layers::new_optiniated(),
            metadata: FileMetadata::default(),
            cell_state: CellState::default(),
            association_rules: AssociationRules::new(),
            parameters: crate::parameters::Parameters::default(),
        }
    }

    /// Subscribe a panel to receive event notifications
    pub fn subscribe(&mut self, mut subscriber: Box<dyn EventSubscriber>) {
        log::debug!("Application: Subscribing panel '{}'", subscriber.name());
        subscriber.set_parameters(&self.parameters);
        self.event_bus.subscribe(subscriber);
    }

    /// Get the number of subscribers
    pub fn subscriber_count(&self) -> usize {
        self.event_bus.subscriber_count()
    }

    /// Set the data source
    pub fn set_data_source(&mut self, mut source: Box<dyn DataSource>) {
        log::info!("Application: Setting data source: {:?}", source.source_type());

        // Clear existing data when switching sources
        self.clear_all();

        // Apply current parameters so the first batch already uses them
        source.apply_parameters(&self.parameters);

        self.data_source = Some(source);
    }

    /// Forward runtime parameters to subscribers and the data source
    ///
    /// Returns early if the parameters haven't changed.
    pub fn set_parameters(&mut self, params: &crate::parameters::Parameters) {
        if *params == self.parameters {
            return;
        }
        let perspective = self.association_rules.perspective();
        self.association_rules =
            AssociationRules::with_windows(params.relation_search_window, params.phy_relation_search_window);
        self.association_rules.set_perspective(perspective);
        self.parameters = params.clone();
        self.event_bus.set_parameters(&self.parameters);
        if let Some(source) = &mut self.data_source {
            source.apply_parameters(&self.parameters);
        }
    }

    /// Drop the active data source and clear all loaded events
    pub fn clear_data_source(&mut self) {
        self.data_source = None;
        self.clear_all();
    }

    /// Cell / UE configuration: the histories of its sections give the one in force at any loaded trace
    pub fn cell_state(&self) -> &CellState {
        &self.cell_state
    }

    /// Get the current data source type
    pub fn data_source_type(&self) -> Option<String> {
        self.data_source.as_ref().map(|s| match s.source_type() {
            super::DataSourceType::File { path, .. } => {
                format!("File: {}", path.display())
            }
            super::DataSourceType::WebSocket { url, .. } => {
                format!("WebSocket: {}", url)
            }
        })
    }

    /// Get layer filters
    pub fn layers(&self) -> &Layers {
        &self.layers
    }

    /// Get mutable layer filters
    pub fn layers_mut(&mut self) -> &mut Layers {
        &mut self.layers
    }

    /// Set layer filters
    pub fn set_layers(&mut self, layers: Layers) {
        self.layers = layers;
    }

    /// Update - poll data source and process new events
    ///
    /// # Errors
    ///
    /// Should be called every frame
    pub fn update(&mut self) -> Result<(), Vec<TramexError>> {
        let mut errors = Vec::new();

        // 1. Poll for new events (separate scope to drop borrow)
        let new_events = if let Some(source) = &mut self.data_source {
            match source.poll() {
                Ok(events) => events,
                Err(e) => {
                    errors.extend(e);
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        // 2. Sync metadata from data source if changed
        let new_meta = self
            .data_source
            .as_ref()
            .and_then(|s| s.metadata())
            .filter(|m| *m != &self.metadata)
            .cloned();
        if let Some(meta) = new_meta {
            log::info!("Application: Synced metadata from source - Technology: {:?}", meta.technology);
            self.metadata = meta;
            self.cell_state.set_metadata(&self.metadata);
            self.association_rules
                .set_perspective(self.metadata.source.unwrap_or_default());
            self.event_bus.notify_metadata_changed(&self.metadata);
        }

        // 3. Process new events (source borrow dropped)
        if !new_events.is_empty() {
            log::debug!("Application: Polled {} new events", new_events.len());
            if let Err(e) = self.process_new_events(new_events) {
                errors.extend(e);
            }
        }

        // 3b. Everything loaded: pending associations end
        if self.data_source.as_ref().is_some_and(|source| !source.has_more()) && !self.event_store.is_complete() {
            let updated = self.event_store.set_complete();
            if !updated.is_empty() {
                let context = EventContext {
                    all_events: self.event_store.events(),
                    current_index: self.event_store.current_index(),
                    layers: &self.layers,
                    metadata: &self.metadata,
                    cell_state: &self.cell_state,
                };
                self.event_bus.notify_relations_updated(&updated, &context);
            }
        }

        // 4. For auto-loading sources, request more data
        if let Some(source) = &mut self.data_source
            && source.is_auto_loading()
            && source.has_more()
            && let Err(e) = source.request_more(&self.layers)
        {
            for error in e {
                if !matches!(error.get_code(), ErrorCode::ParsingLayerNotImplemented) {
                    errors.push(error);
                }
            }
        }

        if errors.is_empty() { Ok(()) } else { Err(errors) }
    }

    /// Process a batch of new events
    ///
    /// # Errors
    fn process_new_events(&mut self, new_events: Vec<tramex_tools::data::Trace>) -> Result<(), Vec<TramexError>> {
        if new_events.is_empty() {
            return Ok(());
        }

        log::debug!("Application: Processing {} new events", new_events.len());

        // Add events to store
        let range = self.event_store.add_events(new_events);

        // Associate the new batch; earlier events may gain links too
        let updated = self
            .event_store
            .compute_associations(&self.association_rules, range.start, self.metadata.dl_mu);

        // Notify all subscribers of new events. The cell state is advanced one event at a time so that
        // subscribers see the configuration in force at the event they are notified about.
        for index in range {
            let Some(event) = self.event_store.events().get(index) else {
                continue;
            };
            self.cell_state.apply(event, index);
            let context = EventContext {
                all_events: self.event_store.events(),
                current_index: self.event_store.current_index(),
                layers: &self.layers,
                metadata: &self.metadata,
                cell_state: &self.cell_state,
            };
            self.event_bus.notify_event_added(event, index, &context);
        }
        if !updated.is_empty() {
            let context = EventContext {
                all_events: self.event_store.events(),
                current_index: self.event_store.current_index(),
                layers: &self.layers,
                metadata: &self.metadata,
                cell_state: &self.cell_state,
            };
            self.event_bus.notify_relations_updated(&updated, &context);
        }

        // For auto-loading sources, automatically navigate to the last event
        if let Some(source) = &self.data_source
            && source.is_auto_loading()
            && let Some(last_index) = self.event_store.len().checked_sub(1)
        {
            self.navigate_to(last_index);
        }

        Ok(())
    }

    /// Navigate to next event (skips disabled layers)
    pub fn navigate_next(&mut self) -> bool {
        let start_index = self.event_store.current_index();
        let total_events = self.event_store.len();

        log::debug!(
            "navigate_next: starting from index {}, total events loaded: {}",
            start_index,
            total_events
        );

        // Search for next enabled event
        loop {
            let can_continue = self.event_store.can_go_next();
            // log::debug!("can_go_next: {} (current: {}, total: {})", can_continue, self.event_store.current_index(), self.event_store.len());

            if !can_continue {
                log::debug!(
                    "Application: Reached end of events at index {}",
                    self.event_store.current_index()
                );
                // Restore original position since we didn't find an enabled event
                self.event_store.set_current(start_index);
                return false;
            }

            self.event_store.go_next();
            let index = self.event_store.current_index();

            if let Some(event) = self.event_store.current() {
                // Check if this event's layer is enabled
                if self.layers.is_layer_enabled(&event.layer) {
                    log::debug!("Application: Navigate next to index {} (layer: {:?})", index, event.layer);

                    let context = EventContext {
                        all_events: self.event_store.events(),
                        current_index: index,
                        layers: &self.layers,
                        metadata: &self.metadata,
                        cell_state: &self.cell_state,
                    };

                    self.event_bus.notify_event_focused(event, index, &context);
                    return true;
                }
                // Continue to next event if layer is disabled
                log::trace!("Skipping event at index {} (layer: {:?} is disabled)", index, event.layer);
            } else {
                // Shouldn't happen, but restore position and return false
                self.event_store.set_current(start_index);
                return false;
            }
        }
    }

    /// Navigate to previous event (skips disabled layers)
    pub fn navigate_previous(&mut self) -> bool {
        let start_index = self.event_store.current_index();

        // Search for previous enabled event
        loop {
            if !self.event_store.can_go_previous() {
                log::debug!("Application: Reached beginning of events");
                return false;
            }

            self.event_store.go_previous();
            let index = self.event_store.current_index();

            if let Some(event) = self.event_store.current() {
                // Check if this event's layer is enabled
                if self.layers.is_layer_enabled(&event.layer) {
                    log::debug!("Application: Navigate previous to index {} (layer: {:?})", index, event.layer);

                    let context = EventContext {
                        all_events: self.event_store.events(),
                        current_index: index,
                        layers: &self.layers,
                        metadata: &self.metadata,
                        cell_state: &self.cell_state,
                    };

                    self.event_bus.notify_event_focused(event, index, &context);
                    return true;
                }
                // Continue to previous event if layer is disabled
            } else {
                // Shouldn't happen, but restore position and return false
                self.event_store.set_current(start_index);
                return false;
            }
        }
    }

    /// Navigate to specific index
    ///
    /// # Panics
    ///
    /// Panic should not happen since we checked
    pub fn navigate_to(&mut self, index: usize) -> bool {
        if self.event_store.set_current(index).is_some() {
            log::debug!("Application: Navigate to index {}", index);

            // Get immutable references after set_current
            let event = self.event_store.current().unwrap(); // Safe: we just checked
            let context = EventContext {
                all_events: self.event_store.events(),
                current_index: index,
                layers: &self.layers,
                metadata: &self.metadata,
                cell_state: &self.cell_state,
            };

            self.event_bus.notify_event_focused(event, index, &context);
            true
        } else {
            false
        }
    }

    /// Check if can navigate to next
    pub fn can_navigate_next(&self) -> bool {
        self.event_store.can_go_next()
    }

    /// Check if can navigate to previous
    pub fn can_navigate_previous(&self) -> bool {
        self.event_store.can_go_previous()
    }

    /// Get current event index
    pub fn current_index(&self) -> usize {
        self.event_store.current_index()
    }

    /// Get total number of loaded events
    pub fn event_count(&self) -> usize {
        self.event_store.len()
    }

    /// Get total event count if known
    pub fn total_event_count(&self) -> Option<usize> {
        self.data_source
            .as_ref()
            .and_then(|s| s.total_count())
            .or_else(|| self.event_store.total_count())
    }

    /// Check if data source is fully loaded
    pub fn is_fully_loaded(&self) -> bool {
        self.data_source.as_ref().map(|s| !s.has_more()).unwrap_or(true)
    }

    /// Get loading progress
    pub fn progress(&self) -> Option<f32> {
        self.data_source
            .as_ref()
            .and_then(|s| s.progress())
            .or_else(|| self.event_store.progress())
    }

    /// Toggle auto-loading for current data source
    pub fn toggle_auto_loading(&mut self) {
        if let Some(source) = &mut self.data_source {
            source.toggle_auto_loading();
            log::info!("Application: Auto-loading toggled to {}", source.is_auto_loading());
        }
    }

    /// Check if auto-loading is enabled
    pub fn is_auto_loading(&self) -> bool {
        self.data_source.as_ref().map(|s| s.is_auto_loading()).unwrap_or(false)
    }

    /// Check if data source has more data available
    pub fn has_more_data(&self) -> bool {
        self.data_source.as_ref().map(|s| s.has_more()).unwrap_or(false)
    }

    /// Request more data from source (for on-demand loading)
    ///
    /// # Errors
    ///
    pub fn request_more_data(&mut self) -> Result<(), Vec<TramexError>> {
        if let Some(source) = &mut self.data_source {
            log::debug!("Application: Requesting more data from source");
            if let Err(e) = source.request_more(&self.layers) {
                log::error!("Application: request_more failed with {} errors", e.len());
                for err in &e {
                    log::error!("  - {:?}: {}", err.get_code(), err.message);
                }
                return Err(e);
            }
            log::debug!("Application: request_more succeeded");
        } else {
            log::warn!("Application: request_more_data called but no data source");
        }
        Ok(())
    }

    /// Clear all events and reset state
    pub fn clear_all(&mut self) {
        log::info!("Application: Clearing all data");

        self.event_store.clear();
        self.metadata = FileMetadata::default();
        self.cell_state.clear();
        self.association_rules
            .set_perspective(self.metadata.source.unwrap_or_default());
        self.event_bus.notify_cleared();
    }

    /// Get reference to event store (for direct access if needed)
    pub fn event_store(&self) -> &EventStore {
        &self.event_store
    }

    /// Get current event
    pub fn current_event(&self) -> Option<&tramex_tools::data::Trace> {
        self.event_store.current()
    }

    /// Get all events
    pub fn events(&self) -> &[tramex_tools::data::Trace] {
        self.event_store.events()
    }

    /// Check if any data is loaded
    pub fn has_data(&self) -> bool {
        !self.event_store.is_empty()
    }

    /// Check if data source is available
    pub fn has_data_source(&self) -> bool {
        self.data_source.is_some()
    }

    /// Get reference to data source (for downcasting to concrete types)
    pub fn data_source(&self) -> Option<&dyn DataSource> {
        self.data_source.as_deref()
    }

    /// Get groups and names of all windowed subscribed panels
    ///
    /// `Main`-group panels are rendered inline and excluded from the list.
    pub fn panel_groups(&self) -> Vec<(super::PanelGroup, &'static str)> {
        self.event_bus.subscriber_groups()
    }

    /// Render all `Main`-group panels inline inside the given UI
    pub fn show_main_panel(&mut self, ui: &mut egui::Ui) {
        self.event_bus.show_main(ui);
    }

    /// Show windows for all subscribed panels
    /// Returns (panel_name, is_open, result) so the caller can update open_windows
    pub fn show_panel_windows(
        &mut self,
        ctx: &egui::Context,
        open_windows: &std::collections::BTreeSet<String>,
    ) -> Vec<(String, bool, Result<(), TramexError>)> {
        self.event_bus.show_windows(ctx, open_windows)
    }

    /// Get file metadata
    pub fn metadata(&self) -> &FileMetadata {
        &self.metadata
    }

    /// Set file metadata (should be called when loading a new file)
    pub fn set_metadata(&mut self, metadata: FileMetadata) {
        log::info!("Application: Setting metadata - Technology: {:?}", metadata.technology);
        self.metadata = metadata;
        self.cell_state.set_metadata(&self.metadata);
        self.association_rules
            .set_perspective(self.metadata.source.unwrap_or_default());
        self.event_bus.notify_metadata_changed(&self.metadata);
    }

    #[cfg(feature = "ai")]
    /// Forward AI config to all subscriber panels
    pub fn set_ai_config(&mut self, key: &str, provider: &tramex_tools::ai::AIProvider, model: &str) {
        self.event_bus.set_ai_config(key, provider, model);
    }
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::missing_panics_doc)]
    use super::*;
    use crate::event_system::FileSource;
    use tramex_tools::interface::interface_file::file_handler::File;

    #[test]
    fn metadata_updates_when_reloading_same_technology() {
        let mut app = Application::new();
        for mu in [0, 2, 2, 1] {
            let content = format!("# Cell 0: nr_arfcn=1 dl_mu={mu}\n10:32:20.000 [RRC] DL 0001 01 CCCH-NR: RRC setup\n");
            let mut source = FileSource::from_file(File::new("test.log".into(), content));
            assert!(source.request_more(&Layers::default()).is_ok());
            app.set_data_source(Box::new(source));
            assert!(app.update().is_ok());
            assert_eq!(app.metadata().dl_mu, Some(mu));
        }
    }
}
