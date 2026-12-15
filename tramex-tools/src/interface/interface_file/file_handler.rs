//! File Handler

use crate::data::{AdditionalInfos, Data, Trace};
use crate::errors::ErrorCode;
use crate::errors::TramexError;
use crate::interface::interface_types::InterfaceTrait;
use crate::interface::layer::Layers;
use crate::interface::parse_config::{FileMetadata, Technology};
use crate::tramex_error;
use std::path::PathBuf;
//use std::collections::HashMap;

use super::file_index::FileIndex;
use super::merged::{self, MergedRow};
use super::utils_file::{parse_block, parse_one_block};

/// The default number of log processed by batch
/// Number of events parsed per batch
pub const BATCH_SIZE: usize = 100;

#[derive(Debug, Clone)]
/// Data structure to store the file.
pub struct File {
    /// Path of the file.
    pub file_path: PathBuf,

    /// Content of the file.
    pub file_content: Vec<String>,

    /// Full read status of the file.
    pub full_read: bool,

    /// the number of log to read each batch
    nb_read: usize,

    /// The previous line number (deprecated - kept for compatibility)
    index_line: usize,

    /// Available
    pub available: bool,

    /// File index for efficient navigation (Option 3)
    pub index: Option<FileIndex>,

    /// Cache of parsed traces (index -> Trace)
    //_parsed_cache: HashMap<usize, Trace>,

    /// Current logical index in the file index
    pub current_log_index: usize,

    /// Rows of a merged log, read from their prefixes (`None` for ordinary logs)
    merged: Option<Result<Vec<MergedRow>, TramexError>>,
}

impl Default for File {
    fn default() -> Self {
        Self {
            file_path: PathBuf::from(""),
            file_content: vec![],
            full_read: false,
            nb_read: BATCH_SIZE,
            index_line: 0,
            available: true,
            index: None,
            //parsed_cache: HashMap::new(),
            current_log_index: 0,
            merged: None,
        }
    }
}

impl InterfaceTrait for File {
    fn get_more_data(&mut self, _layer_list: Layers, data: &mut Data) -> Result<(), Vec<TramexError>> {
        if self.full_read {
            return Ok(());
        }
        if let Some(rows) = self.merged.take() {
            return self.read_merged(rows, data);
        }

        // Parse metadata on first call and build index
        if self.index.is_none() && data.events.is_empty() {
            data.metadata = FileMetadata::parse_from_lines(&self.file_content);

            // Build file index (Option 3)
            log::info!("Building file index...");
            match FileIndex::build_from_lines(&self.file_content) {
                Ok(index) => {
                    log::info!("File index built: {} logs found", index.total_count);
                    self.index = Some(index);
                }
                Err(e) => {
                    log::error!("Failed to build file index: {}", e.message);
                    return Err(vec![e]);
                }
            }
        }

        // Use old batch processing for now (will be optimized later)
        let (mut traces, err_processed) = self.process();

        infer_technology(&traces, data);
        data.events.append(&mut traces);
        errors_to_report(err_processed)
    }

    fn close(&mut self) -> Result<(), TramexError> {
        Ok(())
    }

    fn supports_preloading(&self) -> bool {
        true
    }

    fn get_total_event_count(&self) -> Option<usize> {
        self.index.as_ref().map(|idx| idx.total_count)
    }

    fn is_fully_read(&self) -> bool {
        self.full_read
    }
}

/// Infer the technology from the first RRC canal name if the metadata did not give it
fn infer_technology(traces: &[Trace], data: &mut Data) {
    if data.metadata.technology != Technology::Unknown {
        return;
    }
    if let Some(infos) = traces.iter().find_map(|trace| match &trace.additional_infos {
        AdditionalInfos::RRCInfos(infos) => Some(infos),
        _ => None,
    }) {
        data.metadata.technology = if infos.canal.ends_with("-NR") {
            Technology::NR
        } else {
            Technology::LTE
        };
    }
}

/// Drop the end-of-file and unimplemented-layer errors; fail only on the rest
///
/// # Errors
///
/// Returns the remaining errors, if any
fn errors_to_report(errors: Vec<TramexError>) -> Result<(), Vec<TramexError>> {
    let filtered: Vec<TramexError> = errors
        .into_iter()
        .filter(|tmx_err| {
            !matches!(
                tmx_err.get_code(),
                ErrorCode::EndOfFile | ErrorCode::ParsingLayerNotImplemented
            )
        })
        .collect();
    if filtered.is_empty() { Ok(()) } else { Err(filtered) }
}

impl File {
    /// Create a new file.
    pub fn new(file_path: PathBuf, file_content: String) -> Self {
        let mut lines: Vec<String> = file_content.lines().map(|x| x.to_string()).collect();
        let merged = merged::is_merged(&lines).then(|| merged::strip_prefixes(&mut lines));
        Self {
            file_path,
            file_content: lines,
            full_read: false,
            nb_read: BATCH_SIZE,
            index_line: 0,
            available: true,
            index: None,
            //parsed_cache: HashMap::new(),
            current_log_index: 0,
            merged,
        }
    }

    /// set file mode using a path and content
    pub fn new_file_content(file_path: PathBuf, file_content: String) -> Self {
        Self::new(file_path, file_content)
    }

    /// Read a whole merged log in one batch: every row keeps its Node and original line
    ///
    /// # Errors
    ///
    /// Fails when the prefixes are invalid or a row cannot be parsed
    fn read_merged(&mut self, rows: Result<Vec<MergedRow>, TramexError>, data: &mut Data) -> Result<(), Vec<TramexError>> {
        self.full_read = true;
        let rows = rows.map_err(|err| vec![err])?;
        data.metadata = FileMetadata::parse_from_lines(&self.file_content);
        let ranges: Vec<_> = rows.iter().map(|row| row.lines.clone()).collect();
        let index = FileIndex::from_ranges(&self.file_content, &ranges, true);
        self.current_log_index = index.total_count;
        self.index = Some(index);

        let mut traces = Vec::with_capacity(rows.len());
        let mut errors = Vec::new();
        for row in rows {
            match parse_block(&self.file_content[row.lines.clone()], row.lines.start, true) {
                Ok(mut trace) => {
                    trace.merged = Some(Box::new(row.context));
                    traces.push(trace);
                }
                Err(err) => errors.push(err),
            }
        }
        infer_technology(&traces, data);
        data.events.append(&mut traces);
        errors_to_report(errors)
    }

    /// To update the number of log to read per batch
    pub fn change_nb_read(&mut self, toread: usize) {
        self.nb_read = toread;
    }

    /// To process the file and parse a batch of log
    pub fn process(&mut self) -> (Vec<Trace>, Vec<TramexError>) {
        let (vec_trace, opt_err) = File::process_string(&self.file_content, self.nb_read, &mut self.index_line);
        for one_error in &opt_err {
            if matches!(one_error.get_code(), ErrorCode::EndOfFile) {
                self.full_read = true;
            }
        }
        (vec_trace, opt_err)
    }
    /// To process a string passed in argument, with index and batch to read
    pub fn process_string(lines: &[String], nb_to_read: usize, ix: &mut usize) -> (Vec<Trace>, Vec<TramexError>) {
        let mut traces = vec![];
        let mut errors = vec![];
        for _ in 0..nb_to_read {
            if *ix >= lines.len() {
                errors.push(tramex_error!("End of file".to_string(), ErrorCode::EndOfFile));
                break;
            }
            match parse_one_block(&lines[*ix..], ix) {
                Ok(trace) => {
                    traces.push(trace);
                }
                Err(err) => {
                    log::error!("{}, some events may be missing", err.message);
                    errors.push(err);
                }
            };
        }
        (traces, errors)
    }
}
