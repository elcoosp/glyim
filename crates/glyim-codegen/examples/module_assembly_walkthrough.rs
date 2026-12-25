//! Module-assembly walkthrough: emit MIR bodies into a loadable module image.
//!
//! `BytecodeBackend::generate` writes a flat, unloadable instruction stream;
//! `generate_module_image` is the multi-function seam — it resolves the
//! emitter's fn-table index space and encodes the `glyim.module-image/1`
//! container the VM crate loads. This walkthrough assembles a two-body
//! module (`main` calling `leaf` through the fn-table slot the call
//! interned), loads it back through `decode_module`, and executes it on the
//! bytecode VM — the same path the `vm_interp_diff` differential tests
//! verify against the MIR interpreter.
//!
//! Bodies travel as [`glyim_codegen::CodegenItem`]s: each pairs the body
//! with a [`glyim_type::Symbol`] minted by the single mangler (plan M5.3 —
//! the type-carried replacement for `(String, Arc<Body>)` pairs). Run with:
//!
//! ```text
//! cargo run -p glyim-codegen --example module_assembly_walkthrough
//! ```

use glyim_bytecode_vm::decode_module;
use glyim_codegen::{BytecodeBackend, CodegenItem, OptLevel};
use glyim_core::TargetInfo;
use glyim_core::def_id::{CrateId, DefId, FnDefId, LocalDefId};
use glyim_mir::{
    BasicBlockData, BasicBlockIdx, Body, LocalIdx, MirConst, MirConstKind, Operand, Place,
    SourceInfo, Terminator, TerminatorKind,
};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::{Instance, Substitution, Symbol, Ty};
use std::sync::Arc;

/// `leaf` (local def id 1): a body whose single block returns.
fn leaf_body() -> Arc<Body> {
    let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(1));
    let mut body = Body::dummy(owner);
    body.basic_blocks[BasicBlockIdx::from_usize(0)].terminator = Terminator {
        kind: TerminatorKind::Return,
        source_info: SourceInfo::new(Span::DUMMY),
    };
    Arc::new(body)
}

/// `main` (local def id 0): calls the fn-table slot the call interned for
/// `leaf` (fn-const with local id 1), stores into local 1, resumes at block
/// 1, and returns that local.
fn main_body() -> Arc<Body> {
    let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let mut body = Body::dummy(owner);
    body.basic_blocks[BasicBlockIdx::from_usize(0)].terminator = Terminator {
        kind: TerminatorKind::Call {
            func: Operand::Constant(MirConst {
                kind: MirConstKind::Fn(FnDefId::from_usize(1), Substitution::empty()),
                ty: Ty::UNKNOWN,
                span: Span::DUMMY,
            }),
            args: vec![],
            destination: Place::new(LocalIdx::from_usize(1)),
            target: Some(BasicBlockIdx::from_usize(1)),
        },
        source_info: SourceInfo::new(Span::DUMMY),
    };
    body.basic_blocks.push(BasicBlockData {
        statements: Vec::new(),
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    Arc::new(body)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let backend =
        BytecodeBackend::with_ty_ctx(Arc::new(test_ty_ctx().freeze()), TargetInfo::default())
            .with_opt_level(OptLevel::O0);
    let items = vec![
        CodegenItem::new(Symbol::extern_fn("main"), main_body()),
        CodegenItem::new(
            Instance::new(FnDefId::from_usize(1), Substitution::empty()).symbol(),
            leaf_body(),
        ),
    ];

    // Assemble: every body emitted, fn-table slots resolved, entry picked.
    let image = backend
        .generate_module_image(&items)
        .map_err(|diags| format!("two-body module must assemble: {diags:?}"))?;
    println!(
        "assembled {} body(ies) into {} image bytes",
        items.len(),
        image.len()
    );

    // Load and run: the consumer's path over the emitted artifact.
    let module =
        decode_module(&image).map_err(|err| format!("assembled image must decode: {err:?}"))?;
    println!(
        "module: {} function(s), entry index {}",
        module.functions.len(),
        module.entry
    );
    let result = module
        .run()
        .map_err(|err| format!("decoded module must execute: {err:?}"))?;
    println!("entry returned {result:?} (leaf's unit return surfaces as Int(0))");

    // The O0 contract: assembled jump targets are only accurate at O0
    // (block tables are recorded before the peephole pass), so higher
    // levels are refused explicitly instead of shipping wrong jumps.
    let refused =
        BytecodeBackend::with_ty_ctx(Arc::new(test_ty_ctx().freeze()), TargetInfo::default())
            .with_opt_level(OptLevel::O1)
            .generate_module_image(&items);
    match refused {
        Err(diagnostics) => println!("O1 assembly refused: {}", diagnostics[0]),
        Ok(_) => return Err("O1 assembly must be refused".into()),
    }
    Ok(())
}
