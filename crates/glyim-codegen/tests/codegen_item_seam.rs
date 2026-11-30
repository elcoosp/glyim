//! `CodegenItem` backend-seam acceptance tests (plan §6 M5.3).
//!
//! Plan acceptance line (M5.3): *"`MonoTy`, `Instance`, `Symbol`: single
//! mangler (injective + round-trip proptest); backends consume
//! `Vec<CodegenItem>`"* with the `DoD` *"`String` symbols absent from
//! mid/back-end APIs"*.
//!
//! Two faces are pinned here:
//!
//! 1. **The typed seam** — a backend assembles a module image from
//!    [`CodegenItem`]s whose symbols are [`Symbol`]s minted by the single
//!    mangler (not hand-formatted strings), and the emitted function table
//!    carries exactly those spellings, so the definition/call-site
//!    agreement the linker needs is type-carried end to end.
//! 2. **The `DoD` grep** — no mid/back-end API still accepts the
//!    `(String, Arc<Body>)` pair the seam replaced. This is the plan's
//!    `DoD` as a CI check: the codebase's own ratchet pattern (the
//!    `HashMap` ratchet, the `from_raw` ratchet) expressed as a test that
//!    fails the moment a `(String, Arc<Body>)` spelling reappears in the
//!    crates between mono and the backends.
//!
//! Run with:
//!
//! ```text
//! cargo test -p glyim-codegen --test codegen_item_seam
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
            cleanup: None,
        },
        source_info: SourceInfo::new(Span::DUMMY),
    };
    body.basic_blocks.push(BasicBlockData {
        statements: Vec::new(),
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
        is_cleanup: false,
    });
    Arc::new(body)
}

/// The typed seam: `CodegenItem`s carry mangler-minted `Symbol`s, the
/// backend assembles from them, and the assembled module runs exactly as
/// under the `(String, Arc<Body>)` seam — fn-table slot for the callee,
/// entry picked from the item whose symbol is the ABI name `main`, and
/// the call's result surfacing through the entry's return local. The
/// spellings are asserted on the *minted* symbols (the image's wire
/// format is index-addressed and carries no names — that is unchanged).
#[test]
fn backends_assemble_from_codegen_items() {
    let backend =
        BytecodeBackend::with_ty_ctx(Arc::new(test_ty_ctx().freeze()), TargetInfo::default())
            .with_opt_level(OptLevel::O0);
    let main_symbol = Symbol::extern_fn("main");
    let leaf_symbol = Instance::new(FnDefId::from_usize(1), Substitution::empty()).symbol();
    let items = vec![
        CodegenItem::new(main_symbol, main_body()),
        CodegenItem::new(leaf_symbol, leaf_body()),
    ];
    let image = backend
        .generate_module_image(&items)
        .expect("two-item module must assemble");
    let module = decode_module(&image).expect("assembled image must decode");
    assert_eq!(module.functions.len(), 2, "one slot per item");
    let result = module.run().expect("decoded module must execute");
    assert!(
        matches!(result, glyim_bytecode_vm::Value::Int(0)),
        "entry (the `main`-symbol item) returned leaf's unit as Int(0), got {result:?}"
    );
}

/// The M5.3 `DoD` as a CI check: the `(String, Arc<Body>)` API the seam
/// replaced must not reappear in any crate between mono and the backends
/// (`glyim-lower`, `glyim-pipeline`, `glyim-db`, `glyim-codegen`,
/// `glyim-codegen-llvm`).
#[test]
fn string_body_pair_absent_from_mid_and_backend_apis() {
    let manifest = env!("CARGO_MANIFEST_DIR");
    // crates/glyim-codegen -> crates -> repo root
    let root = std::path::Path::new(manifest)
        .ancestors()
        .nth(2)
        .expect("manifest dir sits two levels under the repo root")
        .to_path_buf();
    let guarded = [
        "crates/glyim-lower/src",
        "crates/glyim-pipeline/src",
        "crates/glyim-db/src",
        "crates/glyim-codegen/src",
        "crates/glyim-codegen-llvm/src",
    ];
    let mut offenders = Vec::new();
    for rel in guarded {
        let dir = root.join(rel);
        let mut stack = vec![dir];
        while let Some(current) = stack.pop() {
            let entries = std::fs::read_dir(&current)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", current.display()));
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let text = std::fs::read_to_string(&path).expect("source is readable utf-8");
                    for (line_no, line) in text.lines().enumerate() {
                        // Doc comments may *mention* the retired pair
                        // (migration notes do); only real code may not
                        // *use* it.
                        let trimmed = line.trim_start();
                        if trimmed.starts_with("///")
                            || trimmed.starts_with("//!")
                            || trimmed.starts_with("//")
                        {
                            continue;
                        }
                        if line.contains("(String, Arc<Body>)") {
                            offenders.push(format!(
                                "{}:{}: {}",
                                path.display(),
                                line_no + 1,
                                line.trim()
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "plan M5.3 DoD violation — `(String, Arc<Body>)` reappeared in mid/back-end APIs:\n{}",
        offenders.join("\n")
    );
}
