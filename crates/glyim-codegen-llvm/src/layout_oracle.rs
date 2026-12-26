//! CO-9a layout-parity oracle (plan §5.3 M4.9 — "Compare `glyim-layout`
//! against LLVM `DataLayout` for generated types"; DoD: *"layout
//! disagreements = 0 or witnessed"*).
//!
//! The oracle runs every type in a corpus through the two independent
//! layout faces the compiler actually uses and reports every disagreement:
//!
//! 1. **The canonical face** — [`glyim_layout::SimpleLayoutComputer`], the
//!    `glyim-layout` crate's own `Size`/`Align` computation (CT-3 checked
//!    arithmetic, niche-encoding enums).
//! 2. **The emitted face** — the backend's production type mapping
//!    [`crate::types::llvm_type_for_ty`] lowered into an LLVM type, then
//!    measured with LLVM's own `TargetData` for the same target triple, so
//!    LLVM — not glyim — recomputes the store size and ABI alignment.
//!
//! A disagreement means one of three drift classes:
//!
//! - the backend's own [`crate::abi::FullLayoutComputer`] re-computed a
//!   layout that disagrees with the canonical crate (the enum-encoding
//!   duplicate is the historical source of this class);
//! - the structural LLVM lowering mis-pads or mis-shapes an aggregate;
//! - the canonical crate rejects a type the backend accepts (or vice
//!   versa), so the two faces never even agree on which types have a
//!   layout.
//!
//! The acceptance criterion the tests pin (plan M4.9 DoD):
//!
//! > **layout disagreements = 0 or witnessed**
//!
//! Everything the oracle compares is reachable user surface: scalars,
//! tuples, arrays, user structs/enums/unions (ADT ids below the builtin
//! `1000..2000` band the structural lowering reserves), references, fat
//! pointers, and function pointers. The default target is
//! `x86_64-unknown-linux-gnu`; [`collect_layout_disagreements_for`] keeps
//! the comparison parameterizable for the other Tier-1 targets.

use glyim_core::AdtId;
use glyim_core::arena::IndexVec;
use glyim_core::primitives::{Abi, FloatTy, IntTy, Mutability, Safety, TargetInfo, UintTy};
use glyim_layout::{LayoutComputer, SimpleLayoutComputer};
use glyim_type::adt_def::{AdtDef, AdtKind, FieldDef, VariantDef, VariantStyle};
use glyim_type::{Ty, TyCtx, TyCtxMut, TyKind};
use inkwell::context::Context;
use inkwell::targets::{InitializationConfig, Target, TargetData};

use crate::types::llvm_type_for_ty;

/// One layout disagreement between the canonical `glyim-layout` face and
/// the LLVM `DataLayout` face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disagreement {
    /// Corpus label of the disagreeing type (stable, human-readable).
    pub label: String,
    /// What disagreed — which face rejected the type, or which measured
    /// property diverged.
    pub kind: DisagreementKind,
}

/// The precise property that disagreed for a corpus type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisagreementKind {
    /// The canonical `glyim-layout` face refused the type outright.
    GlyimLayoutRejected(String),
    /// The backend's production lowering refused the type outright.
    LlvmLoweringRejected(String),
    /// Both faces produced a layout, but the store sizes differ.
    Size {
        /// Canonical `glyim-layout` store size in bytes.
        glyim: u64,
        /// LLVM `TargetData` store size in bytes.
        llvm: u64,
    },
    /// Both faces produced a layout, but the ABI alignments differ.
    Align {
        /// Canonical `glyim-layout` ABI alignment in bytes.
        glyim: u64,
        /// LLVM `TargetData` ABI alignment in bytes.
        llvm: u64,
    },
}

/// One corpus type's measurement as seen by both faces: `size/align`
/// byte pairs, or the rejection reason from the face that refused it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measurement {
    /// Corpus label of the measured type.
    pub label: String,
    /// The canonical `glyim-layout` face: `(store size, ABI align)`.
    pub glyim: Result<(u64, u64), String>,
    /// The emitted face measured through LLVM's `TargetData`:
    /// `(store size, ABI align)`.
    pub llvm: Result<(u64, u64), String>,
}

impl Measurement {
    /// Every disagreement this single measurement carries (0, 1, or 2 —
    /// size and align can diverge independently).
    #[must_use]
    pub fn disagreements(&self) -> Vec<Disagreement> {
        let mut out = Vec::new();
        match (&self.glyim, &self.llvm) {
            (Err(e), _) => out.push(Disagreement {
                label: self.label.clone(),
                kind: DisagreementKind::GlyimLayoutRejected(e.clone()),
            }),
            (_, Err(e)) => out.push(Disagreement {
                label: self.label.clone(),
                kind: DisagreementKind::LlvmLoweringRejected(e.clone()),
            }),
            (Ok((gs, ga)), Ok((ls, la))) => {
                if gs != ls {
                    out.push(Disagreement {
                        label: self.label.clone(),
                        kind: DisagreementKind::Size {
                            glyim: *gs,
                            llvm: *ls,
                        },
                    });
                }
                if ga != la {
                    out.push(Disagreement {
                        label: self.label.clone(),
                        kind: DisagreementKind::Align {
                            glyim: *ga,
                            llvm: *la,
                        },
                    });
                }
            }
        }
        out
    }
}

/// Build the layout-parity corpus: `(label, Ty)` pairs covering every
/// reachable layout shape. ADT ids start at 1 and stay below the builtin
/// `1000..2000` band so user structs take the structural LLVM lowering.
#[must_use]
pub fn parity_corpus(ctx: &mut TyCtxMut) -> Vec<(&'static str, Ty)> {
    let mut corpus: Vec<(&'static str, Ty)> = Vec::new();

    // 1. Scalars and primitives.
    let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
    let i64_ty = ctx.mk_ty(TyKind::Int(IntTy::I64));
    let u8_ty = ctx.mk_ty(TyKind::Uint(UintTy::U8));
    let u16_ty = ctx.mk_ty(TyKind::Uint(UintTy::U16));
    let f32_ty = ctx.mk_ty(TyKind::Float(FloatTy::F32));
    let f64_ty = ctx.mk_ty(TyKind::Float(FloatTy::F64));
    corpus.extend([
        ("bool", ctx.bool_ty()),
        ("char", ctx.mk_ty(TyKind::Char)),
        ("never", ctx.never_ty()),
        ("unit", ctx.unit_ty()),
        ("i8", ctx.mk_ty(TyKind::Int(IntTy::I8))),
        ("i16", ctx.mk_ty(TyKind::Int(IntTy::I16))),
        ("i32", i32_ty),
        ("i64", i64_ty),
        ("isize", ctx.mk_ty(TyKind::Int(IntTy::Isize))),
        ("u8", u8_ty),
        ("u16", u16_ty),
        ("u32", ctx.mk_ty(TyKind::Uint(UintTy::U32))),
        ("u64", ctx.mk_ty(TyKind::Uint(UintTy::U64))),
        ("usize", ctx.mk_ty(TyKind::Uint(UintTy::Usize))),
        ("f32", f32_ty),
        ("f64", f64_ty),
    ]);

    // 2. References and raw pointers (sized pointees stay thin; slice and
    //    `str` pointees become fat `{ptr, len}` pointers).
    let slice_u8 = ctx.mk_ty(TyKind::Slice(u8_ty));
    corpus.push((
        "ref_i32",
        ctx.mk_ref(glyim_type::Region::Erased, i32_ty, Mutability::Not),
    ));
    corpus.push((
        "ref_mut_i64",
        ctx.mk_ref(glyim_type::Region::Erased, i64_ty, Mutability::Mut),
    ));
    corpus.push((
        "raw_ptr_u8",
        ctx.mk_ty(TyKind::RawPtr(u8_ty, Mutability::Not)),
    ));
    corpus.push((
        "ref_slice_u8",
        ctx.mk_ref(glyim_type::Region::Erased, slice_u8, Mutability::Not),
    ));
    corpus.push(("string", ctx.mk_ty(TyKind::String)));
    let fn_sig_substs = ctx.intern_substitution(vec![glyim_type::GenericArg::Ty(i32_ty)]);
    corpus.push((
        "fn_ptr",
        ctx.mk_ty(TyKind::FnPtr(glyim_type::FnSig {
            inputs: fn_sig_substs,
            output: ctx.unit_ty(),
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        })),
    ));

    // 3. Tuples and arrays (structural on the LLVM side).
    let inner_substs = ctx.intern_substitution(vec![
        glyim_type::GenericArg::Ty(u16_ty),
        glyim_type::GenericArg::Ty(i32_ty),
    ]);
    let nested_inner = ctx.mk_ty(TyKind::Tuple(inner_substs));
    let tuple_shapes: [(&str, Vec<Ty>); 8] = [
        ("tuple_empty", vec![]),
        ("tuple_i8", vec![u8_ty]),
        ("tuple_i8_i16", vec![u8_ty, u16_ty]),
        ("tuple_i8_i32", vec![u8_ty, i32_ty]),
        ("tuple_i32_i8", vec![i32_ty, u8_ty]),
        ("tuple_f32_f64", vec![f32_ty, f64_ty]),
        ("tuple_i64_i8_i16_i32", vec![i64_ty, u8_ty, u16_ty, i32_ty]),
        ("tuple_nested", vec![u8_ty, nested_inner]),
    ];
    for (label, fields) in tuple_shapes {
        let args: Vec<glyim_type::GenericArg> =
            fields.into_iter().map(glyim_type::GenericArg::Ty).collect();
        let substs = ctx.intern_substitution(args);
        let tuple = ctx.mk_ty(TyKind::Tuple(substs));
        corpus.push((label, tuple));
    }

    for (label, elem, count) in [
        ("array_u8_0", u8_ty, 0u128),
        ("array_u8_7", u8_ty, 7),
        ("array_i32_3", i32_ty, 3),
        ("array_i64_2", i64_ty, 2),
    ] {
        corpus.push((
            label,
            ctx.mk_ty(TyKind::Array(
                elem,
                glyim_type::Const {
                    kind: glyim_type::ConstKind::Uint(count),
                    ty: elem,
                },
            )),
        ));
    }

    // 4. User structs (structural LLVM lowering — LLVM independently
    //    recomputes size/align from the field list).
    let mut adt_counter: usize = 1;
    let struct_shapes: [(&str, Vec<Ty>); 5] = [
        ("struct_empty", vec![]),
        ("struct_i32", vec![i32_ty]),
        ("struct_i8_i32", vec![u8_ty, i32_ty]),
        ("struct_i32_i8", vec![i32_ty, u8_ty]),
        ("struct_i64_f32_i8", vec![i64_ty, f32_ty, u8_ty]),
    ];
    for (label, fields) in struct_shapes {
        corpus.push((
            label,
            make_struct_ty(ctx, AdtId::from_usize(adt_counter), fields),
        ));
        adt_counter += 1;
    }

    // 5. Enums: fieldless, data-carrying, single-variant, and the
    //    niche-encoding shapes (`Option<&T>`-like) where the canonical
    //    crate packs the discriminant into the pointer's niche.
    let enum_shapes: [(&str, Vec<(&str, Vec<Ty>)>); 7] = [
        ("enum_fieldless_2", vec![("A", vec![]), ("B", vec![])]),
        (
            "enum_fieldless_3",
            vec![("A", vec![]), ("B", vec![]), ("C", vec![])],
        ),
        ("enum_single_variant", vec![("Only", vec![i32_ty])]),
        (
            "enum_data_2",
            vec![("Small", vec![u8_ty]), ("Big", vec![i64_ty])],
        ),
        (
            "enum_data_3",
            vec![
                ("A", vec![i32_ty]),
                ("B", vec![f32_ty]),
                ("C", vec![u16_ty]),
            ],
        ),
        (
            "enum_niche_ref_last",
            vec![("None", vec![]), ("Some", vec![i64_ty])],
        ),
        (
            "enum_niche_ptr",
            vec![("None", vec![]), ("Some", vec![i32_ty])],
        ),
    ];
    for (label, variants) in enum_shapes {
        corpus.push((
            label,
            make_enum_ty(ctx, AdtId::from_usize(adt_counter), variants),
        ));
        adt_counter += 1;
    }

    // 6. A niche enum whose payload is the niche holder: `Option<&i64>`
    //    canonical = pointer-sized; a direct-tag fallback = 16 bytes.
    let some_ref = ctx.mk_ref(glyim_type::Region::Erased, i64_ty, Mutability::Not);
    corpus.push((
        "enum_option_ref",
        make_enum_ty(
            ctx,
            AdtId::from_usize(adt_counter),
            vec![("None", vec![]), ("Some", vec![some_ref])],
        ),
    ));
    adt_counter += 1;

    // 7. A union: every field at offset 0, size = max field size.
    corpus.push((
        "union_i32_f32",
        make_union_ty(ctx, AdtId::from_usize(adt_counter), vec![i32_ty, f32_ty]),
    ));

    corpus
}

/// Build a struct `AdtDef` with the given field types, register it, and
/// return its `Ty` (the glyim-layout test-suite construction pattern).
fn make_struct_ty(ctx: &mut TyCtxMut, adt_id: AdtId, field_tys: Vec<Ty>) -> Ty {
    let mut fields: IndexVec<glyim_type::FieldIdx, FieldDef> = IndexVec::new();
    for (i, ty) in field_tys.into_iter().enumerate() {
        fields.push(FieldDef {
            name: ctx.resolver().intern(&format!("f{i}")),
            ty,
        });
    }
    let def = AdtDef {
        kind: AdtKind::Struct,
        fields,
        variants: vec![VariantDef {
            name: ctx.resolver().intern("S"),
            style: VariantStyle::Unit,
            fields: IndexVec::new(),
        }],
        generic_params: vec![],
    };
    ctx.register_adt(adt_id, def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(adt_id, substs)
}

/// Build an enum `AdtDef` from `(variant-name, field-types)` pairs.
fn make_enum_ty(ctx: &mut TyCtxMut, adt_id: AdtId, variants: Vec<(&str, Vec<Ty>)>) -> Ty {
    let mut fields: IndexVec<glyim_type::FieldIdx, FieldDef> = IndexVec::new();
    let mut variant_defs: Vec<VariantDef> = Vec::with_capacity(variants.len());
    for (name, field_tys) in variants {
        let mut vfields: IndexVec<glyim_type::FieldIdx, FieldDef> = IndexVec::new();
        for (i, ty) in field_tys.into_iter().enumerate() {
            vfields.push(FieldDef {
                name: ctx.resolver().intern(&format!("{name}_f{i}")),
                ty,
            });
        }
        variant_defs.push(VariantDef {
            name: ctx.resolver().intern(name),
            style: if vfields.is_empty() {
                VariantStyle::Unit
            } else {
                VariantStyle::Tuple
            },
            fields: vfields,
        });
        fields.push(FieldDef {
            name: ctx.resolver().intern(name),
            ty: ctx.unit_ty(),
        });
    }
    let def = AdtDef {
        kind: AdtKind::Enum,
        fields,
        variants: variant_defs,
        generic_params: vec![],
    };
    ctx.register_adt(adt_id, def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(adt_id, substs)
}

/// Build a union `AdtDef` with the given field types.
fn make_union_ty(ctx: &mut TyCtxMut, adt_id: AdtId, field_tys: Vec<Ty>) -> Ty {
    let mut fields: IndexVec<glyim_type::FieldIdx, FieldDef> = IndexVec::new();
    for (i, ty) in field_tys.into_iter().enumerate() {
        fields.push(FieldDef {
            name: ctx.resolver().intern(&format!("f{i}")),
            ty,
        });
    }
    let def = AdtDef {
        kind: AdtKind::Union,
        fields,
        variants: vec![VariantDef {
            name: ctx.resolver().intern("U"),
            style: VariantStyle::Unit,
            fields: IndexVec::new(),
        }],
        generic_params: vec![],
    };
    ctx.register_adt(adt_id, def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(adt_id, substs)
}

/// Run the oracle on `target`: for every corpus type, measure both faces
/// (canonical `glyim-layout` and the production LLVM lowering via LLVM's
/// own `TargetData`). The comparison itself is [`Measurement::disagreements`].
///
/// # Errors
///
/// Returns an error when `target`'s LLVM backend or target machine cannot be
/// created — a broken LLVM installation, never a layout question.
pub fn measure_corpus(
    ctx: &TyCtx,
    target: &TargetInfo,
    corpus: &[(&str, Ty)],
) -> Result<Vec<Measurement>, String> {
    initialize_target_arch(target);
    let context = Context::create();
    let triple = inkwell::targets::TargetTriple::create(&target.triple);
    let target_machine = Target::from_triple(&triple)
        .map_err(|err| format!("LLVM backend for {} unavailable: {err}", target.triple))?
        .create_target_machine(
            &triple,
            "generic",
            "",
            inkwell::OptimizationLevel::None,
            inkwell::targets::RelocMode::Default,
            inkwell::targets::CodeModel::Default,
        )
        .ok_or_else(|| format!("LLVM target machine for {} did not build", target.triple))?;
    let target_data: TargetData = target_machine.get_target_data();

    let computer = SimpleLayoutComputer::new(ctx, target.clone());
    let mut measurements = Vec::with_capacity(corpus.len());
    for (label, ty) in corpus {
        let glyim = computer
            .layout_of(*ty)
            .map(|l| (l.size.as_u64(), l.align.as_u64()));
        let glyim = glyim.map_err(|e| format!("{e:?}"));
        let llvm = llvm_type_for_ty(ctx, target, &context, *ty).map(|llvm_ty| {
            (
                target_data.get_store_size(&llvm_ty),
                u64::from(target_data.get_abi_alignment(&llvm_ty)),
            )
        });
        let llvm = llvm.map_err(|e| format!("{}", e[0]));
        measurements.push(Measurement {
            label: (*label).to_owned(),
            glyim,
            llvm,
        });
    }
    Ok(measurements)
}

/// Run the oracle on `target` and return every disagreement (empty ==
/// parity, the plan M4.9 `DoD`).
///
/// # Errors
///
/// Propagates [`measure_corpus`]'s LLVM-backend construction failure.
pub fn collect_layout_disagreements_for(
    ctx: &TyCtx,
    target: &TargetInfo,
    corpus: &[(&str, Ty)],
) -> Result<Vec<Disagreement>, String> {
    Ok(measure_corpus(ctx, target, corpus)?
        .iter()
        .flat_map(Measurement::disagreements)
        .collect())
}

/// Convenience wrapper for the Tier-1 `x86_64` System-V target every
/// backend test and the differential suite use.
///
/// # Errors
///
/// Propagates [`collect_layout_disagreements_for`]'s LLVM-backend
/// construction failure.
pub fn collect_layout_disagreements(
    ctx: &TyCtx,
    corpus: &[(&str, Ty)],
) -> Result<Vec<Disagreement>, String> {
    collect_layout_disagreements_for(ctx, &TargetInfo::x86_64(), corpus)
}

/// Initialize only the LLVM backend the target's triple needs (the oracle
/// is test/inspection infrastructure; it never registers more targets
/// than the comparison requires).
fn initialize_target_arch(target: &TargetInfo) {
    let config = InitializationConfig::default();
    if target.triple.starts_with("x86_64") {
        Target::initialize_x86(&config);
    } else if target.triple.starts_with("aarch64") {
        Target::initialize_aarch64(&config);
    } else {
        Target::initialize_all(&config);
    }
}
