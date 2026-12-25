//! Brute-force layout oracle consumer walkthrough (plan M4.11, CO-10).
//!
//! Prints every corpus field table's three faces side by side — the
//! production `SimpleLayoutComputer` layout, the sequential brute-force
//! minimum (the exact fixed-order contract) and the reorderable
//! brute-force lower bound — then validates the production layout
//! against the brute-force invariants and asserts the differential.
//! This is the runnable proof that the sequential layout arithmetic and
//! the exhaustive search agree on every corpus shape.
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-layout --example brute_force_layout_walkthrough
//! ```

use glyim_core::primitives::{IntTy, TargetInfo, UintTy};
use glyim_layout::brute_force::{
    brute_force_min_size, brute_force_min_size_sequential, validate_aggregate_layout,
};
use glyim_layout::{FieldsShape, LayoutComputer, SimpleLayoutComputer};
use glyim_test::with_fresh_ty_ctx;
use glyim_type::{GenericArg, Ty, TyKind};

fn mint_aggregate(ctx: &mut glyim_type::TyCtxMut, sizes: &[Ty], union: bool) -> Ty {
    let args: Vec<GenericArg> = sizes.iter().map(|t| GenericArg::Ty(*t)).collect();
    if union {
        // Unions mint through AdtDef; tuple path is used for the rest.
        let substs = ctx.intern_substitution(vec![]);
        let mut fields = glyim_core::arena::IndexVec::new();
        for (i, t) in sizes.iter().enumerate() {
            fields.push(glyim_type::FieldDef {
                name: ctx.resolver().intern(&format!("u{i}")),
                ty: *t,
            });
        }
        let def = glyim_type::AdtDef {
            kind: glyim_type::AdtKind::Union,
            fields,
            variants: vec![glyim_type::VariantDef {
                name: ctx.resolver().intern("U"),
                style: glyim_type::adt_def::VariantStyle::Unit,
                fields: glyim_core::arena::IndexVec::new(),
            }],
            generic_params: vec![],
        };
        let adt = glyim_core::AdtId::from_usize(900);
        ctx.register_adt(adt, def);
        ctx.mk_adt(adt, substs)
    } else {
        let substs = ctx.intern_substitution(args);
        ctx.mk_ty(TyKind::Tuple(substs))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    fn by_size(c: &mut glyim_type::TyCtxMut, bytes: u64) -> Ty {
        match bytes {
            1 => c.mk_ty(TyKind::Uint(UintTy::U8)),
            2 => c.mk_ty(TyKind::Int(IntTy::I16)),
            4 => c.mk_ty(TyKind::Int(IntTy::I32)),
            _ => c.mk_ty(TyKind::Int(IntTy::I64)),
        }
    }

    fn mint_tuple(c: &mut glyim_type::TyCtxMut, sizes: &[u64]) -> Ty {
        let tys: Vec<Ty> = sizes.iter().map(|s| by_size(c, *s)).collect();
        let args: Vec<GenericArg> = tys.iter().map(|t| GenericArg::Ty(*t)).collect();
        let substs = c.intern_substitution(args);
        c.mk_ty(TyKind::Tuple(substs))
    }

    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let u64t = by_size(c, 8);
        let u8t = by_size(c, 1);
        vec![
            (
                "tuple {u8, i32}",
                mint_tuple(c, &[1, 4]),
                vec![(1, 1), (4, 4)],
                false,
            ),
            (
                "tuple {i32, u8, i16}",
                mint_tuple(c, &[4, 1, 2]),
                vec![(4, 4), (1, 1), (2, 2)],
                false,
            ),
            (
                "tuple {u64, u8, u8}",
                mint_tuple(c, &[8, 1, 1]),
                vec![(8, 8), (1, 1), (1, 1)],
                false,
            ),
            (
                "tuple {u8; 4}",
                mint_tuple(c, &[1, 1, 1, 1]),
                vec![(1, 1); 4],
                false,
            ),
            (
                "union {u64, u8}",
                mint_aggregate(c, &[u64t, u8t], true),
                vec![(8, 8), (1, 1)],
                true,
            ),
        ]
    });

    println!("M4.11 brute-force layout differential (CO-10), target x86_64");
    println!(
        "{:<20} {:>10} {:>10} {:>8}   verdict",
        "shape", "production", "seq-min", "lower"
    );
    println!("{}", "-".repeat(64));
    let mut disagreements = 0usize;
    for (name, ty, fields, is_union) in &corpus {
        let layout = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64())
            .layout_of(*ty)
            .map_err(|err| format!("corpus layout: {err:?}"))?;
        let prod_size = layout.size.as_u64();
        // Unions keep their members (size = member max, all offsets 0);
        // aggregates are judged by the sequential fixed-order contract.
        let (seq_min, lower, verdict) = if *is_union {
            let max_member = fields.iter().map(|(s, _)| *s).max().unwrap_or(0);
            let ok = prod_size == max_member;
            if !ok {
                disagreements += 1;
            }
            (max_member, max_member, if ok { "ok" } else { "DISAGREE" })
        } else {
            let seq_min = brute_force_min_size_sequential(fields);
            let lower = brute_force_min_size(fields);
            let ok = prod_size == seq_min && prod_size >= lower;
            if !ok {
                disagreements += 1;
            }
            (seq_min, lower, if ok { "ok" } else { "DISAGREE" })
        };
        println!("{name:<20} {prod_size:>10} {seq_min:>10} {lower:>8}   {verdict}");

        // Invariants for every Arbitrary-shape layout (unions judged by
        // the union rules: members at 0, container fits the largest).
        if let FieldsShape::Arbitrary { offsets } = &layout.fields {
            let offs: Vec<u64> = offsets.iter().map(|o| o.as_u64()).collect();
            validate_aggregate_layout(prod_size, layout.align.as_u64(), fields, &offs, *is_union)
                .map_err(|err| {
                format!("production layout must satisfy the brute-force invariants: {err:?}")
            })?;
        }
    }

    // The scalar faces: direct-tag enum and array stride scans.
    let tag = glyim_layout::brute_force::brute_force_direct_tag_min_size(1, &[(0, 1), (4, 4)]);
    let stride = glyim_layout::brute_force::brute_force_array_stride(4, 4);
    println!("{}", "-".repeat(64));
    println!("direct-tag enum (u8 tag + i32 payload): {tag} bytes");
    println!("array stride (i32):                     {stride} bytes");
    println!("{}", "-".repeat(64));
    assert_eq!(
        disagreements, 0,
        "plan M4.11 DoD: production layouts must match the brute-force contracts"
    );
    println!("plan M4.11 differential: production == sequential minimum on every corpus shape");
    Ok(())
}
