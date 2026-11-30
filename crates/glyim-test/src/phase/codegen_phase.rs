use std::sync::Arc;

/// `CodegenTester`.
pub struct CodegenTester;

impl CodegenTester {
    /// Generate an object/executable from emit-ready [`glyim_codegen::CodegenItem`]s
    /// (plan M5.3: the typed `(Symbol, body)` seam that replaced the
    /// `(String, Arc<Body>)` pairs). Build the items with
    /// [`glyim_type::Symbol::fn_symbol`]/[`glyim_type::Instance::symbol`]
    /// so the spelling matches what the pipeline's mono phase mints.
    pub fn generate(
        backend: &dyn glyim_codegen::CodegenBackend,
        items: &[glyim_codegen::CodegenItem],
        output: &std::path::Path,
    ) -> glyim_diag::CompResult<()> {
        backend.generate(items, output)
    }
    /// `generate_function`.
    pub fn generate_function(
        backend: &dyn glyim_codegen::CodegenBackend,
        body: &Arc<glyim_mir::Body>,
    ) -> glyim_diag::CompResult<Vec<u8>> {
        backend.generate_function(body)
    }
}
