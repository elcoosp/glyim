use glyim_db::{CrateConfig, Database};
use std::path::PathBuf;
use std::sync::Arc;

/// `TestDbBuilder`.
pub struct TestDbBuilder {
    name: Option<String>,
    target_triple: Option<String>,
    opt_level: u8,
    files: Vec<(PathBuf, Arc<str>)>,
}

impl TestDbBuilder {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            name: None,
            target_triple: None,
            opt_level: 0,
            files: Vec::new(),
        }
    }
    /// name.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    /// `target_triple`.
    #[must_use]
    pub fn target_triple(mut self, triple: impl Into<String>) -> Self {
        self.target_triple = Some(triple.into());
        self
    }
    /// `opt_level`.
    #[must_use]
    pub fn opt_level(mut self, level: u8) -> Self {
        self.opt_level = level;
        self
    }
    /// file.
    #[must_use]
    pub fn file(mut self, path: impl Into<PathBuf>, content: impl Into<Arc<str>>) -> Self {
        self.files.push((path.into(), content.into()));
        self
    }
    /// build.
    #[must_use]
    pub fn build(self) -> Database {
        let config = CrateConfig {
            name: self.name.unwrap_or_else(|| "test".to_string()),
            target_triple: self
                .target_triple
                .unwrap_or_else(|| "x86_64-unknown-linux-gnu".to_string()),
            opt_level: self.opt_level,
        };
        let db = Database::new(config);
        for (path, content) in &self.files {
            if let Err(err) = db.vfs().add_file_content(path, Arc::clone(content)) {
                unreachable!("fixture sources are far below the VFS length gate: {err}");
            }
        }
        db
    }
}

impl Default for TestDbBuilder {
    fn default() -> Self {
        Self::new()
    }
}
