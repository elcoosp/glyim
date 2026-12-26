use crate::assertions::span::{assert_span_pushed, assert_spans_balanced};
use crate::*;

#[test]
fn test_pipeline_compiler_construction() {
    let backend = mock::MockCodegen::new();
    let _compiler = harness::compiler::PipelineCompiler::new(std::sync::Arc::new(backend)
        as std::sync::Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>);
}

#[test]
fn test_frontend_only_compiler() {
    use harness::compiler::TestCompiler;
    let compiler = harness::compiler::FrontendOnlyCompiler;
    let output = compiler.compile(
        "fn main() {}",
        std::path::Path::new("test.g"),
        glyim_span::FileId::from_usize(9999),
        &[],
    );
    assert!(output.syntax_tree.is_some());
}

#[test]
fn test_frontend_tester() {
    let trace = FrontendTester::new("fn main() {}").run();
    assert!(trace.parse_tree.is_some());
}

#[test]
fn test_mir_assert() {
    let ctx = test_frozen_ty_ctx();
    let body = glyim_mir::Body::dummy(glyim_core::def_id::DefId::new(
        glyim_core::def_id::CrateId::from_usize(0),
        glyim_core::def_id::LocalDefId::from_usize(0),
    ));
    let _ = assert_mir(&ctx, &body)
        .block_count(1)
        .local_count(1)
        .block_terminator(glyim_mir::BasicBlockIdx::from_usize(0), "Unreachable");
}

#[test]
fn test_span_assertions() {
    use crate::mock::lower_ctx::SpanOp;
    let ops = vec![SpanOp::Push(glyim_span::Span::DUMMY), SpanOp::Pop];
    assert_spans_balanced(&ops);
    assert_span_pushed(&ops, glyim_span::Span::DUMMY);
}

/// Phase 9.2: macro expansion runs *during* the live pipeline compile.
/// A builtin macro (`stringify!`) is only valid if the expander rewrites it
/// before the rest of the pipeline sees the source; without expansion the
/// `stringify!` token would be an unrecognized item and the compile would
/// fail. Asserting success therefore proves expansion is wired into the driver.
#[test]
fn test_pipeline_runs_macro_expansion_builtin() {
    use crate::harness::compiler::TestCompiler;
    let backend = mock::MockCodegen::new();
    let compiler = harness::compiler::PipelineCompiler::new(std::sync::Arc::new(backend)
        as std::sync::Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>);
    let src = "fn main() { let _ = stringify!(hello world); }";
    let out = compiler.compile(
        src,
        std::path::Path::new("test.g"),
        glyim_span::FileId::from_usize(1),
        &[],
    );
    assert!(
        out.diagnostics.is_empty(),
        "builtin-macro source should compile via the live pipeline (expansion ran): {:?}",
        out.diagnostics
    );
}

/// Phase 9.2: a procedural macro dispatched through an injected
/// `glyim_proc_macro::Registry` expands *during* the live pipeline compile.
/// The registry's `mk` macro rewrites `mk!(x)` into the statement
/// `let z = 4;`, so the source `fn main() { mk!(x); }` only compiles if the
/// proc-macro expansion actually ran before type-checking.
#[test]
fn test_pipeline_runs_proc_macro_via_registry() {
    use crate::harness::compiler::TestCompiler;
    use glyim_proc_macro::Registry;
    use glyim_syntax::SyntaxKind;

    let mut registry = Registry::new();
    // `mk!(x)` -> `4;` (a bare integer-literal statement). Whitespace tokens are
    // not preserved through the expander's green reconstruction, so the output
    // tokens are chosen to need no separator (`4` followed by `;` is valid
    // glyim with no adjacent identifier collision).
    registry.register(
        "mk",
        |_input: &[(SyntaxKind, String)]| -> Vec<(SyntaxKind, String)> {
            vec![
                (SyntaxKind::IntLit, "4".to_string()),
                (SyntaxKind::Semicolon, ";".to_string()),
            ]
        },
    );

    let backend = mock::MockCodegen::new();
    let compiler = harness::compiler::PipelineCompiler::new(std::sync::Arc::new(backend)
        as std::sync::Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>)
    .with_proc_registry(Some(std::sync::Arc::new(registry)));

    let src = "fn main() { mk!(x) }";
    let out = compiler.compile(
        src,
        std::path::Path::new("test.g"),
        glyim_span::FileId::from_usize(1),
        &[],
    );
    assert!(
        out.diagnostics.is_empty(),
        "proc-macro source should compile via the live pipeline (expansion ran): {:?}",
        out.diagnostics
    );
}

/// Phase double: `AnalysisTester` builds the crate def-map over a valid
/// source and surfaces the def-map in the trace.
#[test]
fn test_analysis_tester_builds_def_map() {
    let trace = AnalysisTester::new("fn main() {}").run_def_map();
    assert!(
        trace.def_map.is_some(),
        "the def-map phase double must populate `def_map`"
    );
    assert!(
        !trace.has_errors(),
        "valid source must not error: {:?}",
        trace.all_diagnostics()
    );
}

/// Phase double: a parse error stops the analysis tester before the
/// def-map is built (phase gating, no def-map over a broken tree).
#[test]
fn test_analysis_tester_stops_at_parse_error() {
    let trace = AnalysisTester::new("fn main( {").run_def_map();
    assert!(
        trace.has_errors(),
        "broken syntax must surface a parse diagnostic"
    );
    assert!(
        trace.def_map.is_none(),
        "def_map must stay unset when parsing failed"
    );
}

/// Phase double: `FrontendTester` drives parse → def-map → HIR → typeck and
/// returns the typeck result for a well-typed program.
#[test]
fn test_frontend_tester_reaches_typeck() {
    let trace = FrontendTester::new("fn main() -> i32 { 42 }").run();
    assert!(trace.parse_tree.is_some(), "parse tree must be populated");
    assert!(trace.def_map.is_some(), "def-map must be populated");
    assert!(
        trace.typeck_result.is_some(),
        "typeck result must be populated"
    );
    assert!(
        !trace.has_errors(),
        "valid program must not error: {:?}",
        trace.all_diagnostics()
    );
}

/// Phase double: `CodegenTester` delegates to the injected backend double
/// and the mock records the call.
#[test]
fn test_codegen_tester_delegates_to_mock_backend() {
    let mock = mock::MockCodegen::new();
    CodegenTester::generate(&mock, &[], std::path::Path::new("out.o")).expect("mock generate");
    let calls = mock.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body_count, 0);
    assert_eq!(calls[0].output_path, std::path::PathBuf::from("out.o"));
}

/// Phase double: `MockBorrowckCtx` satisfies `BorrowckCtx` for the private
/// stub contract and accepts a dummy body through the real borrow checker.
#[test]
fn test_mock_borrowck_ctx_checks_dummy_body() {
    let ty_ctx = test_frozen_ty_ctx();
    let body = glyim_mir::Body::dummy(glyim_core::def_id::DefId::new(
        glyim_core::def_id::CrateId::from_usize(0),
        glyim_core::def_id::LocalDefId::from_usize(0),
    ));
    let ctx = mock::MockBorrowckCtx::new(&ty_ctx, &body);
    let result = MirGenTester::check_borrows(&ctx, &body);
    assert!(
        result.errors.is_empty(),
        "dummy body must borrow-check cleanly: {:?}",
        result.errors
    );
}

/// Phase double: `MockLowerCtx` answers only what the test registered and
/// never fabricates an ADT definition.
#[test]
fn test_mock_lower_ctx_registers_and_looks_up() {
    use glyim_core::def_id::AdtId;
    use glyim_core::interner::Interner;
    use glyim_lower::LowerCtx;
    use glyim_type::FieldIdx;

    let ty_ctx = test_frozen_ty_ctx();
    let mut mock = mock::MockLowerCtx::new(&ty_ctx);
    let adt = AdtId::from_usize(7);
    let interner = Interner::new();
    let field = interner.intern("field");
    let variant = interner.intern("variant");
    mock.add_field_index(adt, 0, field, FieldIdx::from_usize(2));
    mock.add_variant_index(adt, variant, 1);

    assert_eq!(
        mock.field_index_by_name(adt, 0, field),
        Some(FieldIdx::from_usize(2))
    );
    assert_eq!(mock.variant_index_by_name(adt, variant), Some(1));
    assert_eq!(mock.field_index_by_name(adt, 1, field), None);
    assert_eq!(mock.variant_index_by_name(adt, variant), Some(1));
    let def = mock.adt_def(adt);
    assert!(
        def.variants.is_empty(),
        "unregistered ADT def is empty, not fabricated"
    );
}

/// Phase double: `MockLowerCtx` lowers a real typed body from the typeck
/// phase into MIR without panicking on unregistered queries.
#[test]
fn test_mir_gen_tester_lowers_typed_body() {
    let source = "fn main() -> i32 { 42 }";
    let parse = glyim_frontend::parse_to_syntax(source, glyim_span::FileId::from_usize(0));
    assert!(parse.diagnostics.is_empty(), "{:?}", parse.diagnostics);
    let mut interner = glyim_core::interner::Interner::new();
    let (def_map, def_diags) = glyim_def_map::build_def_map(
        &parse.root,
        glyim_core::def_id::CrateId::from_usize(0),
        interner.clone(),
    );
    assert!(def_diags.is_empty(), "{def_diags:?}");
    let (hir, hir_diags) =
        glyim_hir::pipeline_api::lower_crate_for_pipeline(&parse.root, &mut interner);
    assert!(hir_diags.is_empty(), "{hir_diags:?}");
    let ty_ctx_mut = glyim_type::TyCtxMut::new(interner.clone());
    let trait_ctx = glyim_solve::TraitContext::new();
    let mut solver = glyim_solve::SimpleTraitSolver::new(&trait_ctx);
    let (ty_ctx, typeck) = glyim_typeck::typeck_crate(ty_ctx_mut, &def_map, &hir, &mut solver);
    assert!(typeck.diagnostics.is_empty(), "{:?}", typeck.diagnostics);
    let (_, typed) = typeck
        .typed_bodies
        .first()
        .expect("typeck produced a main body");
    let mut ctx = mock::MockLowerCtx::new(&ty_ctx);
    let body = MirGenTester::lower_body(&mut ctx, typed).expect("lowering succeeds");
    assert!(
        !body.basic_blocks.is_empty(),
        "lowered body must have at least one block"
    );
}

/// Phase double: `MirGenTester::optimize` runs the MIR optimizer over a
/// dummy body and returns the optimized body.
#[test]
fn test_mir_gen_tester_optimizes_dummy_body() {
    let ty_ctx = test_frozen_ty_ctx();
    let body = std::sync::Arc::new(glyim_mir::Body::dummy(glyim_core::def_id::DefId::new(
        glyim_core::def_id::CrateId::from_usize(0),
        glyim_core::def_id::LocalDefId::from_usize(0),
    )));
    let optimized = MirGenTester::optimize(&ty_ctx, &body).expect("dummy body optimizes");
    assert_eq!(
        optimized.owner, body.owner,
        "optimizer must preserve the body owner"
    );
}

/// Phase 9.2 / LANG-MACRO-PROC-DECL: a procedural macro invoked from user
/// code expands during the live pipeline compile and the expanded program
/// runs on the MIR interpreter to the macro-supplied exit code. The
/// in-process `Registry` mirrors the state a `dlopen`ed cdylib populates.
#[test]
fn test_pipeline_runs_proc_macro_and_interprets_expanded_program() {
    use crate::harness::compiler::TestCompiler;
    use crate::harness::interpreter_runner::InterpRunner;
    use glyim_proc_macro::Registry;
    use glyim_syntax::SyntaxKind;

    let mut registry = Registry::new();
    registry.register(
        "mk",
        |_input: &[(SyntaxKind, String)]| -> Vec<(SyntaxKind, String)> {
            vec![(SyntaxKind::IntLit, "42".to_string())]
        },
    );

    let backend = mock::MockCodegen::new();
    let compiler = harness::compiler::PipelineCompiler::new(std::sync::Arc::new(backend)
        as std::sync::Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>)
    .with_proc_registry(Some(std::sync::Arc::new(registry)));

    let src = "fn main() -> i32 { mk!(x) }";
    let out = compiler.compile(
        src,
        std::path::Path::new("test.g"),
        glyim_span::FileId::from_usize(1),
        &[],
    );
    assert!(
        out.diagnostics.is_empty(),
        "proc-macro source should compile via the live pipeline (expansion ran): {:?}",
        out.diagnostics
    );
    let ty_ctx = out.ty_ctx.clone().expect("typeck produced a TyCtx");
    let result = InterpRunner::new(out.mir_bodies.clone(), ty_ctx, out.entry_main)
        .run(std::time::Duration::from_secs(30));
    assert!(!result.timed_out, "interpreter timed out");
    assert_eq!(
        result.exit_code,
        Some(42),
        "expanded `mk!(x)` must exit with the proc-macro-supplied 42 (stderr: {})",
        result.stderr
    );
}
