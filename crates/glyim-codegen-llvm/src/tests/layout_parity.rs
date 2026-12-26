//! CO-9a layout-parity oracle tests (plan §5.3 M4.9).
//!
//! Plan acceptance line, pinned here verbatim (M4.9 DoD):
//!
//! > **layout disagreements = 0 or witnessed**
//!
//! and its source rule (CO-9a): *"Compare `glyim-layout` against LLVM
//! `DataLayout` for generated types"*. The first test asserts the `DoD` over
//! the full [`glyim_codegen_llvm::layout_oracle::parity_corpus`]; the
//! shape-specific tests below give reviewers a per-shape verdict when the
//! aggregate fails. A disagreement printed by a failure is one of the two
//! faces disagreeing about store size or ABI alignment — the exact
//! "layout disagreement" the `DoD` forbids.

use crate::layout_oracle::{
    Disagreement, DisagreementKind, collect_layout_disagreements, collect_layout_disagreements_for,
    parity_corpus,
};
use glyim_core::primitives::TargetInfo;
use glyim_test::with_fresh_ty_ctx;

/// Format the disagreement list the way test failures and the walkthrough
/// example print it (stable order, one line per disagreement).
fn format_disagreements(disagreements: &[Disagreement]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for d in disagreements {
        match &d.kind {
            DisagreementKind::GlyimLayoutRejected(e) => {
                let _ = writeln!(out, "{}: canonical glyim-layout rejected: {e}", d.label);
            }
            DisagreementKind::LlvmLoweringRejected(e) => {
                let _ = writeln!(out, "{}: LLVM lowering rejected: {e}", d.label);
            }
            DisagreementKind::Size { glyim, llvm } => {
                let _ = writeln!(
                    out,
                    "{}: store size glyim-layout={} vs llvm TargetData={}",
                    d.label, glyim, llvm
                );
            }
            DisagreementKind::Align { glyim, llvm } => {
                let _ = writeln!(
                    out,
                    "{}: ABI align glyim-layout={} vs llvm TargetData={}",
                    d.label, glyim, llvm
                );
            }
        }
    }
    out
}

/// Plan M4.9 `DoD` over the full corpus: zero disagreements between the
/// canonical `glyim-layout` face and the LLVM `TargetData` face.
#[test]
fn m04_09_zero_layout_disagreements_vs_llvm_datalayout() {
    let (ctx, corpus) = with_fresh_ty_ctx(parity_corpus);
    let disagreements = collect_layout_disagreements(&ctx, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "plan M4.9 DoD violated — layout disagreements = {} (allowed: 0 or witnessed):\n{}",
        disagreements.len(),
        format_disagreements(&disagreements)
    );
}

/// Scalars must agree bit-for-bit on store size and ABI alignment.
#[test]
fn m04_09_scalar_parity() {
    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let all = parity_corpus(c);
        all.into_iter()
            .filter(|(label, _)| {
                !(label.starts_with("tuple_")
                    || label.starts_with("array_")
                    || label.starts_with("struct_")
                    || label.starts_with("enum_")
                    || label.starts_with("union_")
                    || label.starts_with("ref_")
                    || label.starts_with("raw_")
                    || *label == "string"
                    || *label == "fn_ptr")
            })
            .collect::<Vec<_>>()
    });
    let disagreements = collect_layout_disagreements(&ctx, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "scalar shapes disagree:\n{}",
        format_disagreements(&disagreements)
    );
}

/// Structural aggregates (tuples, arrays, user structs) — LLVM lowers
/// these structurally, so its `TargetData` recomputation is a genuinely
/// independent layout opinion.
#[test]
fn m04_09_structural_aggregate_parity() {
    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let all = parity_corpus(c);
        all.into_iter()
            .filter(|(label, _)| {
                label.starts_with("tuple_")
                    || label.starts_with("array_")
                    || label.starts_with("struct_")
            })
            .collect::<Vec<_>>()
    });
    let disagreements = collect_layout_disagreements(&ctx, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "structural aggregates disagree:\n{}",
        format_disagreements(&disagreements)
    );
}

/// Enum shapes, including the niche-encoding `Option<&T>`-like forms the
/// canonical crate packs into the pointer niche. The backend must agree
/// with the canonical crate *and* with LLVM's recomputation of the
/// emitted type.
#[test]
fn m04_09_enum_parity_including_niche_shapes() {
    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let all = parity_corpus(c);
        all.into_iter()
            .filter(|(label, _)| label.starts_with("enum_"))
            .collect::<Vec<_>>()
    });
    let disagreements = collect_layout_disagreements(&ctx, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "enum shapes disagree (niche encodings included):\n{}",
        format_disagreements(&disagreements)
    );
}

/// Pointers, fat pointers, and `str`/slice pointees.
#[test]
fn m04_09_pointer_and_fat_pointer_parity() {
    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let all = parity_corpus(c);
        all.into_iter()
            .filter(|(label, _)| {
                label.starts_with("ref_")
                    || label.starts_with("raw_")
                    || *label == "string"
                    || *label == "fn_ptr"
            })
            .collect::<Vec<_>>()
    });
    let disagreements = collect_layout_disagreements(&ctx, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "pointer/fat-pointer shapes disagree:\n{}",
        format_disagreements(&disagreements)
    );
}

/// The corpus itself is a stable surface: labels are unique and the scalar
/// anchors pin the exact sizes the rest of the compiler leans on
/// (`usize` = 8/8, `bool` = 1/1, `f64` = 8/8 on `x86_64`). Guards the
/// oracle against a corpus edit silently dropping coverage.
#[test]
fn m04_09_corpus_pins_anchors_and_unique_labels() {
    let corpus = with_fresh_ty_ctx(parity_corpus).1;
    let mut labels: Vec<&str> = corpus.iter().map(|(l, _)| *l).collect();
    labels.sort_unstable();
    let unique = labels.len();
    labels.dedup();
    assert_eq!(unique, labels.len(), "corpus labels must be unique");

    for anchor in ["usize", "bool", "f64", "enum_option_ref", "struct_i8_i32"] {
        let (ctx, corpus) = with_fresh_ty_ctx(parity_corpus);
        let pair = corpus
            .iter()
            .find(|item| item.0 == anchor)
            .unwrap_or_else(|| panic!("anchor {anchor} missing from the corpus"));
        let ds = collect_layout_disagreements(&ctx, std::slice::from_ref(pair))
            .expect("layout oracle runs");
        assert!(
            ds.is_empty(),
            "anchor {anchor} disagrees:\n{}",
            format_disagreements(&ds)
        );
    }
}

/// Tier-1 second target: the aarch64 System-V model. Every scalar the
/// corpus carries must agree with LLVM's own aarch64 `DataLayout`.
#[test]
fn m04_09_aarch64_scalar_parity() {
    use glyim_layout::LayoutComputer;
    use glyim_layout::SimpleLayoutComputer;
    use glyim_type::TyKind;

    let target = TargetInfo::aarch64();
    let (ctx, corpus) = with_fresh_ty_ctx(parity_corpus);
    inkwell::targets::Target::initialize_aarch64(&inkwell::targets::InitializationConfig::default());
    let context = inkwell::context::Context::create();
    let triple = inkwell::targets::TargetTriple::create(&target.triple);
    let machine = inkwell::targets::Target::from_triple(&triple)
        .expect("aarch64 target must be available")
        .create_target_machine(
            &triple,
            "generic",
            "",
            inkwell::OptimizationLevel::None,
            inkwell::targets::RelocMode::Default,
            inkwell::targets::CodeModel::Default,
        )
        .expect("aarch64 target machine must build");
    let target_data = machine.get_target_data();
    let computer = SimpleLayoutComputer::new(&ctx, target.clone());
    for (label, ty) in &corpus {
        // Scalar-only slice: aggregates lower opaque on the backend side
        // and are covered by the x86_64 oracle end to end.
        let kind = ctx.ty_kind(*ty);
        if !matches!(
            kind,
            TyKind::Bool
                | TyKind::Char
                | TyKind::Int(_)
                | TyKind::Uint(_)
                | TyKind::Float(_)
                | TyKind::Unit
                | TyKind::Never
        ) {
            continue;
        }
        let g = computer
            .layout_of(*ty)
            .unwrap_or_else(|e| panic!("{label}: canonical layout failed: {e:?}"));
        let llvm_ty = crate::types::llvm_type_for_ty(&ctx, &target, &context, *ty)
            .unwrap_or_else(|e| panic!("{label}: LLVM lowering failed: {e:?}"));
        assert_eq!(
            g.size.as_u64(),
            target_data.get_store_size(&llvm_ty),
            "{label}: aarch64 store size disagrees"
        );
        assert_eq!(
            g.align.as_u64(),
            u64::from(target_data.get_abi_alignment(&llvm_ty)),
            "{label}: aarch64 ABI alignment disagrees"
        );
    }
    // The full oracle face is parameterized per target; exercise it too so
    // the aarch64 run reports the same structured disagreements.
    let disagreements =
        collect_layout_disagreements_for(&ctx, &target, &corpus).expect("layout oracle runs");
    assert!(
        disagreements.is_empty(),
        "aarch64 full-oracle run disagrees:\n{}",
        format_disagreements(&disagreements)
    );
}
