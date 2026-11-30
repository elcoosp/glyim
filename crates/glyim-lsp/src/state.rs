use crate::database::AnalysisDatabase;
use crate::driver::AnalysisMessage;
use crate::driver::warn_dropped_send;
use glyim_db::Database;
use glyim_span::FileId;
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// `LspState`.
pub struct LspState {
    /// `Struct`.
    pub db: Database,
    open_files: FxHashMap<PathBuf, (FileId, i32)>,
    analysis: Arc<AnalysisDatabase>,
    driver_tx: Option<tokio::sync::mpsc::Sender<AnalysisMessage>>,
}

impl LspState {
    /// new.
    pub fn new(db: Database) -> Self {
        let analysis = Arc::new(AnalysisDatabase::new());
        Self {
            db,
            open_files: FxHashMap::default(),
            analysis,
            driver_tx: None,
        }
    }

    /// `start_driver`.
    pub fn start_driver(&mut self) {
        if self.driver_tx.is_some() {
            return;
        }
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        // T130-PATCHED [LSP-6]: driver needs the sender to enqueue
        // dependent re-analysis.
        let driver =
            crate::driver::AnalysisDriver::new(self.analysis.clone(), rx, tx.clone(), None);
        tokio::spawn(driver.run());
        self.driver_tx = Some(tx);
    }

    /// `did_open`.
    pub fn did_open(&mut self, path: PathBuf, content: String, version: i32) {
        // The M3.2 VFS length gate can refuse an oversized source; the LSP
        // answers with a log line and keeps its state untouched (no file id,
        // no open-file entry) rather than indexing a document no span in it
        // could address.
        let file_id = match self
            .db
            .vfs()
            .add_file_content(&path, Arc::from(content.clone()))
        {
            Ok(id) => id,
            Err(err) => {
                tracing::warn!("refusing to open source past the length gate: {err}");
                return;
            }
        };
        self.open_files.insert(path.clone(), (file_id, version));
        if let Some(tx) = &self.driver_tx {
            if let Err(err) = tx.try_send(AnalysisMessage::FileChanged {
                path,
                content,
                version,
            }) {
                warn_dropped_send(err);
            }
        }
    }

    /// `did_change`.
    pub fn did_change(&mut self, path: PathBuf, content: String, version: i32) {
        if let Some(&(file_id, _)) = self.open_files.get(&path) {
            // The id came from `open_files`, so the write cannot fail by
            // construction; a failure means the VFS invariant broke, and
            // the dropped edit must surface instead of silently losing it.
            if let Err(err) = self
                .db
                .vfs()
                .set_file_content(file_id, Arc::from(content.clone()))
            {
                tracing::warn!("did_change refused by the VFS ({err}); edit dropped");
            }
            self.open_files.insert(path.clone(), (file_id, version));
            if let Some(tx) = &self.driver_tx {
                if let Err(err) = tx.try_send(AnalysisMessage::FileChanged {
                    path,
                    content,
                    version,
                }) {
                    warn_dropped_send(err);
                }
            }
        } else {
            tracing::warn!("did_change for unopened file: {:?}", path);
        }
    }

    /// `did_close`.
    pub fn did_close(&mut self, path: &PathBuf) {
        if let Some(tx) = &self.driver_tx {
            if let Err(err) = tx.try_send(AnalysisMessage::FileClosed { path: path.clone() }) {
                warn_dropped_send(err);
            }
        }
        self.open_files.remove(path);
    }

    /// `file_content`.
    pub fn file_content(&self, path: &PathBuf) -> Option<String> {
        let &(file_id, _) = self.open_files.get(path)?;
        self.db.vfs().file_content(file_id).map(|s| s.to_string())
    }

    /// `file_id`.
    pub fn file_id(&self, path: &PathBuf) -> Option<FileId> {
        self.open_files.get(path).map(|&(id, _)| id)
    }

    /// Analysis database handle; only the test modules read it.
    #[cfg(test)]
    pub(crate) fn analysis(&self) -> &Arc<AnalysisDatabase> {
        &self.analysis
    }
}
