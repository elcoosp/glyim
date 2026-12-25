//! `CodegenItem`/`Symbol` consumer walkthrough (plan M5.3 seam).
//!
//! The path every backend consumer takes after the seam swap:
//! `Instance → Symbol → CodegenItem → generate_module_image → decode →
//! execute`. The walkthrough also shows the single mangler's contract
//! faces — injectivity (two instantiations never collide), round-trip
//! (`Symbol::parse` inverts the spelling), and the extern-name boundary —
//! so a consumer can verify their symbols before handing them to a
//! backend. Run with:
//!
//! ```text
//! cargo run -p glyim-codegen --example codegen_item_walkthrough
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
use glyim_type::{Instance, ParsedSymbol, Substitution, Symbol, Ty};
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
    // 1. Mint symbols through the single mangler — never format a string
    //    yourself. A generic instantiation carries its substitutions;
    //    two instantiations of the same fn get distinct spellings. The
    //    substitution handle is interned through a `TyCtxMut` (the same
    //    public face the pipeline's mono phase uses; the raw
    //    `(index, len)` parts are crate-internal).
    let mut ty_ctx = test_ty_ctx();
    let u8_ty = ty_ctx.mk_ty(glyim_type::TyKind::Uint(glyim_core::primitives::UintTy::U8));
    let substs = ty_ctx.intern_substitution(vec![
        glyim_type::GenericArg::Ty(u8_ty),
        glyim_type::GenericArg::Ty(ty_ctx.unit_ty()),
    ]);
    let plain = Instance::new(FnDefId::from_usize(7), Substitution::empty()).symbol();
    let instantiated = Instance::new(FnDefId::from_usize(7), substs).symbol();
    println!("plain fn 7:          {}", plain.as_str());
    println!("fn 7 at (3,2):       {}", instantiated.as_str());
    assert_ne!(plain.as_str(), instantiated.as_str(), "injective");

    // 2. Round-trip: parse inverts the mangling (the linker-facing
    //    contract the proptests pin).
    match Symbol::parse(instantiated.as_str()) {
        Some(ParsedSymbol::Fn {
            def_id,
            subst_index,
            subst_len,
        }) => {
            println!("parsed back:         fn {def_id} at ({subst_index}, {subst_len})");
        }
        other => return Err(format!("round-trip failed: {other:?}").into()),
    }

    // 3. Family faces: closures, statics, consts and drop glue each own
    //    their namespace; extern (ABI) names travel verbatim. `Symbol` is
    //    opaque — the spelling shows only through `as_str`/`parse`.
    println!(
        "closure 4:           {}",
        Symbol::closure(glyim_core::def_id::ClosureId::from_usize(4)).as_str()
    );
    println!(
        "static 2:            {}",
        Symbol::static_item(glyim_core::def_id::StaticDefId::from_usize(2)).as_str()
    );
    println!(
        "extern `malloc`:     {}",
        Symbol::extern_fn("malloc").as_str()
    );

    // 4. Build the items and assemble through the typed seam: the entry
    //    body carries the ABI name `main`, the callee the mangled
    //    instantiation it was collected under.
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
    let image = backend
        .generate_module_image(&items)
        .map_err(|diags| format!("two-item module must assemble: {diags:?}"))?;
    println!(
        "assembled {} item(s) into {} image bytes",
        items.len(),
        image.len()
    );

    // 5. Load and run the artifact (the consumer's path).
    let module =
        decode_module(&image).map_err(|err| format!("assembled image must decode: {err:?}"))?;
    let result = module
        .run()
        .map_err(|err| format!("decoded module must execute: {err:?}"))?;
    println!("entry returned {result:?} (leaf's unit return surfaces as Int(0))");
    Ok(())
}
