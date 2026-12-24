use crate::mock::TestDbBuilder;
use std::path::PathBuf;
use std::sync::Arc;

/// `AnalysisTester`.
pub struct AnalysisTester {
    source: String,
}

impl AnalysisTester {
    /// new.
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
        }
    }

    /// Parses the source and builds the crate def-map over the parse tree.
    ///
    /// The trace carries the parse diagnostics, the parse tree, the def-map
    /// and the def-map diagnostics so a test can isolate the definition-map
    /// phase. A parse error stops before the def-map is built (`def_map`
    /// stays `None`), mirroring the frontend pipeline's phase gating.
    #[must_use]
    pub fn run_def_map(self) -> super::CompilationTrace {
        let mut trace = super::CompilationTrace::default();
        let parse =
            glyim_frontend::parse_to_syntax(&self.source, glyim_span::FileId::from_usize(0));
        trace.parse_diagnostics = parse.diagnostics;
        trace.parse_tree = Some(parse.root.clone());
        let _db = TestDbBuilder::new()
            .name("analysis_test")
            .file(PathBuf::from("test.g"), Arc::from(self.source.as_str()))
            .build();
        if trace
            .parse_diagnostics
            .iter()
            .any(glyim_diag::GlyimDiagnostic::is_error)
        {
            return trace;
        }
        let (def_map, def_map_diagnostics) = glyim_def_map::build_def_map(
            &parse.root,
            glyim_core::def_id::CrateId::from_usize(0),
            glyim_core::interner::Interner::new(),
        );
        trace.def_map = Some(def_map);
        trace.def_map_diagnostics = def_map_diagnostics;
        trace
    }
}
