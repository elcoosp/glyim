//! Constant propagation with dataflow analysis and cross-block propagation.
//! Uses a worklist algorithm to propagate constant values across basic blocks.
//! Supports Int, Uint, Bool, Char, and Float constants.

use glyim_mir::*;
use glyim_span::Span;
use glyim_type::{Ty, TyCtx};
use rustc_hash::FxHashMap;

type BlockMap = FxHashMap<LocalIdx, Option<MirConst>>;

fn const_eq(a: &MirConst, b: &MirConst) -> bool {
    if std::mem::discriminant(&a.kind) != std::mem::discriminant(&b.kind) {
        return false;
    }
    if a.ty != b.ty {
        return false;
    }
    match (&a.kind, &b.kind) {
        (MirConstKind::Int(a_val), MirConstKind::Int(b_val)) => a_val == b_val,
        (MirConstKind::Uint(a_val), MirConstKind::Uint(b_val)) => a_val == b_val,
        (MirConstKind::Bool(a_val), MirConstKind::Bool(b_val)) => a_val == b_val,
        (MirConstKind::Char(a_val), MirConstKind::Char(b_val)) => a_val == b_val,
        (MirConstKind::FloatBits(a_val), MirConstKind::FloatBits(b_val)) => a_val == b_val,
        (MirConstKind::Unit, MirConstKind::Unit) => true,
        (MirConstKind::Aggregate(a), MirConstKind::Aggregate(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| const_eq(x, y))
        }
        _ => false,
    }
}

fn maps_equal(a: &BlockMap, b: &BlockMap) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (k, v) in a {
        match b.get(k) {
            None => return false,
            Some(bv) => match (v, bv) {
                (None, None) => continue,
                (Some(c1), Some(c2)) => {
                    if !const_eq(c1, c2) {
                        return false;
                    }
                }
                _ => return false,
            },
        }
    }
    // Also check keys in b that are not in a (though len check already covers it, but do it for safety)
    for k in b.keys() {
        if !a.contains_key(k) {
            return false;
        }
    }
    true
}

fn merge_maps(mut into: BlockMap, other: &BlockMap) -> BlockMap {
    for (local, other_val) in other {
        match into.get(local) {
            None => {
                into.insert(*local, other_val.clone());
            }
            Some(existing) => {
                let equal = match (existing, other_val) {
                    (None, None) => true,
                    (Some(e), Some(o)) => const_eq(e, o),
                    _ => false,
                };
                if !equal {
                    into.insert(*local, None);
                }
            }
        }
    }
    into
}

fn operand_to_const(op: &Operand, locals: &BlockMap) -> Option<MirConst> {
    match op {
        Operand::Constant(c) => Some(c.clone()),
        Operand::Copy(place) | Operand::Move(place) => {
            if place.projection.is_empty() {
                locals.get(&place.local).and_then(std::clone::Clone::clone)
            } else {
                None
            }
        }
    }
}

fn evaluate_rvalue_to_const(
    rv: &Rvalue,
    locals: &BlockMap,
    ctx: &TyCtx,
    ty: Ty,
) -> Option<MirConst> {
    match rv {
        Rvalue::Use(op) => operand_to_const(op, locals),
        Rvalue::BinaryOp(op, ops) => {
            let left = operand_to_const(&ops[0], locals)?;
            let right = operand_to_const(&ops[1], locals)?;
            match (left.kind, right.kind) {
                (MirConstKind::Int(l), MirConstKind::Int(r)) => {
                    // C4 (no host panics on compiler input): the foldable
                    // arithmetic uses `checked_*` and *declines to fold* on
                    // overflow instead of panicking (the `i128` wrap class
                    // the M4.6 random-MIR driver caught in the `Uint` arm
                    // here) or silently substituting a wrong value — this
                    // includes `Div`/`Rem` by zero (GAP-0009, closed).
                    let result = match op {
                        glyim_core::primitives::BinOp::Add => l.checked_add(r)?,
                        glyim_core::primitives::BinOp::Sub => l.checked_sub(r)?,
                        glyim_core::primitives::BinOp::Mul => l.checked_mul(r)?,
                        // GAP-0009 closed: fold only when `checked_div`
                        // returns `Some`. A zero divisor (or `MIN / -1`
                        // overflow) declines the fold (`?` → `None`), leaving
                        // the operation in the MIR so the runtime panics
                        // exactly as at `-O0` — never a silent `0`.
                        glyim_core::primitives::BinOp::Div => l.checked_div(r)?,
                        glyim_core::primitives::BinOp::Rem => l.checked_rem(r)?,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Int(result),
                        ty: left.ty,
                        span: left.span,
                    })
                }
                (MirConstKind::Uint(l), MirConstKind::Uint(r)) => {
                    // Same C4 contract as the `Int` arm: overflow declines
                    // the fold (the raw `l - r` here was a host panic on
                    // generated `Uint(0) - Uint(1)` MIR — found by the
                    // M4.6 random-valid-MIR driver).
                    let result = match op {
                        glyim_core::primitives::BinOp::Add => l.checked_add(r)?,
                        glyim_core::primitives::BinOp::Sub => l.checked_sub(r)?,
                        glyim_core::primitives::BinOp::Mul => l.checked_mul(r)?,
                        // GAP-0009 closed: fold only when `checked_div`
                        // returns `Some`. A zero divisor (or `MIN / -1`
                        // overflow) declines the fold (`?` → `None`), leaving
                        // the operation in the MIR so the runtime panics
                        // exactly as at `-O0` — never a silent `0`.
                        glyim_core::primitives::BinOp::Div => l.checked_div(r)?,
                        glyim_core::primitives::BinOp::Rem => l.checked_rem(r)?,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Uint(result),
                        ty: left.ty,
                        span: left.span,
                    })
                }
                (MirConstKind::Bool(l), MirConstKind::Bool(r)) => {
                    let result = match op {
                        glyim_core::primitives::BinOp::And => l && r,
                        glyim_core::primitives::BinOp::Or => l || r,
                        glyim_core::primitives::BinOp::Eq => l == r,
                        glyim_core::primitives::BinOp::Ne => l != r,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Bool(result),
                        ty: left.ty,
                        span: left.span,
                    })
                }
                (MirConstKind::FloatBits(l), MirConstKind::FloatBits(r)) => {
                    let lf = f64::from_bits(l);
                    let rf = f64::from_bits(r);
                    let result = match op {
                        glyim_core::primitives::BinOp::Add => lf + rf,
                        glyim_core::primitives::BinOp::Sub => lf - rf,
                        glyim_core::primitives::BinOp::Mul => lf * rf,
                        glyim_core::primitives::BinOp::Div => {
                            if rf == 0.0 {
                                0.0
                            } else {
                                lf / rf
                            }
                        }
                        glyim_core::primitives::BinOp::Eq => {
                            if lf == rf {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        glyim_core::primitives::BinOp::Ne => {
                            if lf == rf {
                                0.0
                            } else {
                                1.0
                            }
                        }
                        glyim_core::primitives::BinOp::Lt => {
                            if lf < rf {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        glyim_core::primitives::BinOp::Gt => {
                            if lf > rf {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        glyim_core::primitives::BinOp::LtEq => {
                            if lf <= rf {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        glyim_core::primitives::BinOp::GtEq => {
                            if lf >= rf {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::FloatBits(result.to_bits()),
                        ty: left.ty,
                        span: left.span,
                    })
                }
                _ => None,
            }
        }
        Rvalue::UnaryOp(op, operand) => {
            let c = operand_to_const(operand, locals)?;
            match c.kind {
                MirConstKind::Int(v) => {
                    let result = match op {
                        glyim_core::primitives::UnOp::Neg => -v,
                        glyim_core::primitives::UnOp::Not => !v,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Int(result),
                        ty: c.ty,
                        span: c.span,
                    })
                }
                MirConstKind::Uint(v) => {
                    let result = match op {
                        glyim_core::primitives::UnOp::Not => !v,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Uint(result),
                        ty: c.ty,
                        span: c.span,
                    })
                }
                MirConstKind::Bool(v) => {
                    let result = match op {
                        glyim_core::primitives::UnOp::Not => !v,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::Bool(result),
                        ty: c.ty,
                        span: c.span,
                    })
                }
                MirConstKind::FloatBits(v) => {
                    let f = f64::from_bits(v);
                    let result = match op {
                        glyim_core::primitives::UnOp::Neg => -f,
                        _ => return None,
                    };
                    Some(MirConst {
                        kind: MirConstKind::FloatBits(result.to_bits()),
                        ty: c.ty,
                        span: c.span,
                    })
                }
                _ => None,
            }
        }
        Rvalue::Aggregate(kind, operands) => {
            // Handle aggregates of constants (tuples, arrays, structs) — plan
            // §15.3: generalize beyond the empty-tuple (Unit) case. If every
            // operand is itself a constant, fold the whole aggregate into a
            // single `MirConstKind::Aggregate`.
            let mut field_consts = Vec::with_capacity(operands.len());
            for op in operands {
                {
                    let c = operand_to_const(op, locals)?;
                    field_consts.push(c);
                }
            }
            match kind {
                AggregateKind::Tuple | AggregateKind::Array(_) => {
                    if field_consts.is_empty() {
                        // Empty tuple is the unit value.
                        Some(MirConst {
                            kind: MirConstKind::Unit,
                            ty: ctx.unit_ty(),
                            span: Span::DUMMY,
                        })
                    } else {
                        Some(MirConst {
                            kind: MirConstKind::Aggregate(field_consts),
                            ty,
                            span: Span::DUMMY,
                        })
                    }
                }
                _ => None,
            }
        }
        Rvalue::Ref(_place, _borrow_kind) => {
            // References to constants are not representable; return None.
            None
        }
        // Casts must NOT be constant-folded to their operand's constant.
        // `-3.5 as i32` is an *integer* `-3`, not a `FloatBits(-3.5)`. The
        // previous `operand_to_const(op, locals)` returned the source
        // operand's constant verbatim, silently dropping the cast: the
        // caller then saw `Add(FloatBits(-3.5), Int(1000))` — mismatched
        // types at codegen ("add: mismatched types"). Same for
        // `(f as i32) & 255` ("bitand: expected integer types"). Codegen
        // handles every `CastKind` correctly, so returning `None` here
        // leaves the cast in the MIR and it lowers correctly.
        Rvalue::Cast(_, _, _) => None,
        Rvalue::Repeat(op, _) => operand_to_const(op, locals),
        Rvalue::Discriminant(_) | Rvalue::Len(_) => None,
    }
}

fn replace_operand(op: &mut Operand, locals: &BlockMap) -> bool {
    match op {
        Operand::Copy(place) | Operand::Move(place) => {
            if place.projection.is_empty()
                && let Some(Some(c)) = locals.get(&place.local)
            {
                *op = Operand::Constant(c.clone());
                return true;
            }
            false
        }
        Operand::Constant(_) => false,
    }
}

fn replace_in_rvalue(rv: &mut Rvalue, locals: &BlockMap) -> bool {
    match rv {
        Rvalue::Use(op) => replace_operand(op, locals),
        Rvalue::BinaryOp(_, ops) => {
            let a = replace_operand(&mut ops[0], locals);
            let b = replace_operand(&mut ops[1], locals);
            a || b
        }
        Rvalue::UnaryOp(_, op) => replace_operand(op, locals),
        Rvalue::Ref(_, _) => false,
        Rvalue::Aggregate(_, operands) => {
            let mut changed = false;
            for op in operands {
                changed = replace_operand(op, locals) || changed;
            }
            changed
        }
        Rvalue::Discriminant(_) | Rvalue::Len(_) => false,
        Rvalue::Cast(_, op, _) => replace_operand(op, locals),
        Rvalue::Repeat(op, _) => replace_operand(op, locals),
    }
}

pub(crate) fn run(ctx: &TyCtx, body: &mut Body) {
    let num_blocks = body.basic_blocks.len();
    if num_blocks == 0 {
        return;
    }

    let mut preds = vec![Vec::new(); num_blocks];
    for i in 0..num_blocks {
        let bb = BasicBlockIdx::from_usize(i);
        let block = &body.basic_blocks[bb];
        for succ in super::cfg_simplify::terminator_successors(&block.terminator) {
            let succ_idx = succ.to_raw() as usize;
            if succ_idx < num_blocks {
                preds[succ_idx].push(i);
            }
        }
    }

    let mut in_maps: Vec<Option<BlockMap>> = vec![None; num_blocks];
    // Per-block ENTRY maps (the `in_maps` above holds the *exit* state, since
    // it is written after the block's transfer). The rewrite phase must start
    // from the entry state and simulate the block statement-by-statement;
    // applying the exit map to every statement folded `read x; x = c` to `c`
    // (MIR-1).
    let mut entry_maps: Vec<Option<BlockMap>> = vec![None; num_blocks];
    let mut changed = true;
    let mut iteration = 0;
    const MAX_ITERATIONS: usize = 1000;

    while changed && iteration < MAX_ITERATIONS {
        changed = false;
        iteration += 1;
        for bb_idx in 0..num_blocks {
            let mut incoming = BlockMap::default();
            for &pred_idx in &preds[bb_idx] {
                if let Some(ref pred_out) = in_maps[pred_idx] {
                    incoming = merge_maps(incoming, pred_out);
                }
            }
            if preds[bb_idx].is_empty() && bb_idx != 0 {
                continue;
            }

            let mut out = incoming.clone();
            entry_maps[bb_idx] = Some(incoming.clone());
            let block = &body.basic_blocks[BasicBlockIdx::from_usize(bb_idx)];
            // Locals *defined* (assigned) in this block. A local defined with a
            // non-constant rvalue must be recorded as `None` (wild) in `out`,
            // NOT left absent. "Absent" means "this block does not define the
            // local, so its value flows in from predecessors"; "present as None"
            // means "this block defines it but the value is not a compile-time
            // constant". Treating a defined-non-constant local as absent lets
            // `merge_maps` adopt a sibling predecessor's constant and fold a
            // phi (e.g. `match { A(v) => v, B => 0 }` → `move(local1)`) into a
            // wrong constant -- a silent miscompile (constant-propagation over
            // a divergent merge).
            let mut defined: rustc_hash::FxHashSet<LocalIdx> = rustc_hash::FxHashSet::default();
            for stmt in &block.statements {
                if let StatementKind::Assign(place, rvalue) = &stmt.kind {
                    out.remove(&place.local);
                    defined.insert(place.local);
                    // CONSTPROP-ALIAS-KILL: a write through a pointer
                    // (`p[Deref] = v`, `p[Deref, Field(0)] = v`) can alias *any*
                    // local. Removing only `place.local`'s constant left the
                    // aliased local folded: `x = 0; p = &x; *p = 7; x`
                    // propagated `x = 0` and folded the return to 0. Kill every
                    // tracked constant on such a write (same conservatism as
                    // the `Call` terminator below).
                    if place
                        .projection
                        .iter()
                        .any(|p| matches!(p, ProjectionElem::Deref))
                    {
                        out.clear();
                        defined.clear();
                    } else if place.projection.is_empty()
                        && let Some(c) =
                            evaluate_rvalue_to_const(rvalue, &out, ctx, body.locals[place.local].ty)
                    {
                        out.insert(place.local, Some(c));
                    }
                }
            }
            // A defined local that wasn't re-inserted above is non-constant:
            // pin it to `None` so the merge sees it as wild.
            for d in &defined {
                out.entry(*d).or_insert(None);
            }

            // T001-PATCHED [OPT-1]: a `Call` terminator may write through
            // any live reference and mutate global/indirect state, so we
            // conservatively kill all constants before the successor's
            // entry map inherits them. Without this, a folded constant can
            // survive across a call and produce a wrong result, e.g.
            //   let mut a = 5; let r = &mut a; inc(r); a + 1  // must be 7
            // would fold `a + 1` to 6.
            if matches!(
                &block.terminator.kind,
                glyim_mir::TerminatorKind::Call { .. }
            ) {
                out.clear();
            }

            let changed_this = match &in_maps[bb_idx] {
                None => true,
                Some(old) => !maps_equal(old, &out),
            };
            if changed_this {
                in_maps[bb_idx] = Some(out);
                changed = true;
            }
        }
    }

    // Cache local types so the rewrite loop can read them without holding a
    // second borrow of `body` alongside the mutable `basic_blocks` borrow.
    let local_tys: Vec<Ty> = body.locals.iter().map(|l| l.ty).collect();

    for (bb_idx, entry_map) in entry_maps.iter().enumerate() {
        let Some(entry) = entry_map.clone() else {
            continue;
        };
        let block = &mut body.basic_blocks[BasicBlockIdx::from_usize(bb_idx)];
        // Simulate the block from its *entry* state, updating the map after
        // each assignment with the same transfer the fixpoint used. Applying a
        // single (exit) map to every statement would fold `_2 = move _1` to
        // whatever `_1` held at the *end* of the block — e.g. in
        // `_1 = 10; _2 = _1; _1 = 3` it would rewrite `_2 = _1` to `3`
        // instead of `10` (MIR-1, silent wrong values).
        let mut map = entry;
        for stmt in &mut block.statements {
            if let StatementKind::Assign(place, rvalue) = &mut stmt.kind {
                replace_in_rvalue(rvalue, &map);
                let local = place.local;
                // CONSTPROP-ALIAS-KILL-RW: mirror the analysis loop. A write
                // through a `Deref` can alias any local, so it must drop every
                // tracked constant — otherwise `x = 0; p = &x; *p = 7; x`
                // keeps `x = 0` in the map and folds the final read to 0.
                if place
                    .projection
                    .iter()
                    .any(|p| matches!(p, ProjectionElem::Deref))
                {
                    map.clear();
                } else if place.projection.is_empty() {
                    let ty = local_tys[local.index()];
                    match evaluate_rvalue_to_const(rvalue, &map, ctx, ty) {
                        Some(c) => {
                            map.insert(local, Some(c));
                        }
                        None => {
                            map.insert(local, None);
                        }
                    }
                } else {
                    // A projected assignment (e.g. `_1.0 = ..`) does not give
                    // `_1` a constant value; pin it wild.
                    map.insert(local, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_core::primitives::IntTy;
    use glyim_test::with_fresh_ty_ctx;
    use rustc_hash::FxHashMap;

    #[test]
    fn folds_all_constant_tuple_to_aggregate_const() {
        // Plan §15.3: an `Aggregate` rvalue whose every operand is a constant
        // must fold to a single `MirConstKind::Aggregate`, carrying the tuple
        // type and the element constants in order.
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| c.mk_ty(glyim_type::TyKind::Int(IntTy::I32)));
        let rv = Rvalue::Aggregate(
            AggregateKind::Tuple,
            vec![
                Operand::Constant(MirConst {
                    kind: MirConstKind::Int(1),
                    ty: int_ty,
                    span: Span::DUMMY,
                }),
                Operand::Constant(MirConst {
                    kind: MirConstKind::Int(2),
                    ty: int_ty,
                    span: Span::DUMMY,
                }),
            ],
        );
        let result = evaluate_rvalue_to_const(&rv, &FxHashMap::default(), &ctx, int_ty);
        let c = result.expect("tuple of constants must fold to an aggregate const");
        assert_eq!(
            ctx.ty_kind(c.ty),
            ctx.ty_kind(int_ty),
            "folded const must carry the passed type"
        );
        match &c.kind {
            MirConstKind::Aggregate(elems) => {
                assert_eq!(elems.len(), 2, "must preserve element count");
                assert!(matches!(elems[0].kind, MirConstKind::Int(1)));
                assert!(matches!(elems[1].kind, MirConstKind::Int(2)));
            }
            other => panic!("expected Aggregate, got {other:?}"),
        }
    }

    // GAP-0009 regression tests: division/remainder by zero (and the
    // `MIN / -1` overflow) must DECLINE to fold, leaving the operation
    // in the MIR so the runtime panics exactly as it does at `-O0`.
    // Folding them to `0` was a silent class-b miscompile at `-O2`.
    fn binop_int_const(
        ctx: &TyCtx,
        ty: Ty,
        op: glyim_core::primitives::BinOp,
        l: i128,
        r: i128,
    ) -> Option<MirConst> {
        let rv = Rvalue::BinaryOp(
            op,
            [
                Operand::Constant(MirConst {
                    kind: MirConstKind::Int(l),
                    ty,
                    span: Span::DUMMY,
                }),
                Operand::Constant(MirConst {
                    kind: MirConstKind::Int(r),
                    ty,
                    span: Span::DUMMY,
                }),
            ],
        );
        evaluate_rvalue_to_const(&rv, &FxHashMap::default(), ctx, ty)
    }

    fn binop_uint_const(
        ctx: &TyCtx,
        ty: Ty,
        op: glyim_core::primitives::BinOp,
        l: u128,
        r: u128,
    ) -> Option<MirConst> {
        let rv = Rvalue::BinaryOp(
            op,
            [
                Operand::Constant(MirConst {
                    kind: MirConstKind::Uint(l),
                    ty,
                    span: Span::DUMMY,
                }),
                Operand::Constant(MirConst {
                    kind: MirConstKind::Uint(r),
                    ty,
                    span: Span::DUMMY,
                }),
            ],
        );
        evaluate_rvalue_to_const(&rv, &FxHashMap::default(), ctx, ty)
    }

    #[test]
    fn div_rem_by_zero_decline_to_fold() {
        use glyim_core::primitives::BinOp;
        let (ctx, (int_ty, uint_ty)) = with_fresh_ty_ctx(|c| {
            (
                c.mk_ty(glyim_type::TyKind::Int(IntTy::I32)),
                c.mk_ty(glyim_type::TyKind::Uint(
                    glyim_core::primitives::UintTy::U32,
                )),
            )
        });
        for op in [BinOp::Div, BinOp::Rem] {
            assert!(
                binop_int_const(&ctx, int_ty, op, 5, 0).is_none(),
                "signed {op:?} by zero must decline to fold (GAP-0009)"
            );
            assert!(
                binop_uint_const(&ctx, uint_ty, op, 5, 0).is_none(),
                "unsigned {op:?} by zero must decline to fold (GAP-0009)"
            );
        }
        // `i128::MIN / -1` overflows checked_div the same way.
        assert!(
            binop_int_const(&ctx, int_ty, BinOp::Div, i128::MIN, -1).is_none(),
            "MIN / -1 must decline to fold (GAP-0009)"
        );
        assert!(
            binop_int_const(&ctx, int_ty, BinOp::Rem, i128::MIN, -1).is_none(),
            "MIN % -1 must decline to fold (GAP-0009)"
        );
        // Ordinary division/remainder still fold.
        let q = binop_int_const(&ctx, int_ty, BinOp::Div, 10, 2).expect("10 / 2 folds");
        assert!(matches!(q.kind, MirConstKind::Int(5)));
        let r = binop_int_const(&ctx, int_ty, BinOp::Rem, 10, 3).expect("10 % 3 folds");
        assert!(matches!(r.kind, MirConstKind::Int(1)));
    }

    #[test]
    fn non_constant_operand_blocks_fold() {
        // A tuple with a non-constant operand must NOT fold to an aggregate
        // const (the inner constant-prop map has no entry for the operand).
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| c.mk_ty(glyim_type::TyKind::Int(IntTy::I32)));
        let rv = Rvalue::Aggregate(
            AggregateKind::Tuple,
            vec![
                Operand::Constant(MirConst {
                    kind: MirConstKind::Int(1),
                    ty: int_ty,
                    span: Span::DUMMY,
                }),
                // A place that is not in the constant map → blocks folding.
                Operand::Copy(Place::new(LocalIdx::from_usize(0))),
            ],
        );
        let result = evaluate_rvalue_to_const(&rv, &FxHashMap::default(), &ctx, int_ty);
        assert!(
            result.is_none(),
            "aggregate with a non-constant operand must not fold"
        );
    }
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use glyim_core::primitives::{BinOp, FloatTy, UintTy, UnOp};
    use glyim_test::with_fresh_ty_ctx;

    fn c_int(v: i128, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Int(v),
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_uint(v: u128, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Uint(v),
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_float(v: f64, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::FloatBits(v.to_bits()),
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_bool(v: bool, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Bool(v),
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_char(v: char, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Char(v),
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_unit(ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Unit,
            ty,
            span: Span::DUMMY,
        }
    }

    fn c_agg(elems: Vec<MirConst>, ty: Ty) -> MirConst {
        MirConst {
            kind: MirConstKind::Aggregate(elems),
            ty,
            span: Span::DUMMY,
        }
    }

    fn eval(ctx: &TyCtx, rv: &Rvalue, ty: Ty) -> Option<MirConst> {
        evaluate_rvalue_to_const(rv, &FxHashMap::default(), ctx, ty)
    }

    fn eval_with(ctx: &TyCtx, rv: &Rvalue, locals: &BlockMap, ty: Ty) -> Option<MirConst> {
        evaluate_rvalue_to_const(rv, locals, ctx, ty)
    }

    fn binop(op: BinOp, l: Operand, r: Operand) -> Rvalue {
        Rvalue::BinaryOp(op, [l, r])
    }

    fn unop(op: UnOp, o: Operand) -> Rvalue {
        Rvalue::UnaryOp(op, o)
    }

    fn int_of(c: &MirConst) -> i128 {
        match c.kind {
            MirConstKind::Int(v) => v,
            ref other => panic!("expected Int, got {other:?}"),
        }
    }

    fn uint_of(c: &MirConst) -> u128 {
        match c.kind {
            MirConstKind::Uint(v) => v,
            ref other => panic!("expected Uint, got {other:?}"),
        }
    }

    fn bool_of(c: &MirConst) -> bool {
        match c.kind {
            MirConstKind::Bool(v) => v,
            ref other => panic!("expected Bool, got {other:?}"),
        }
    }

    fn float_of(c: &MirConst) -> f64 {
        match c.kind {
            MirConstKind::FloatBits(bits) => f64::from_bits(bits),
            ref other => panic!("expected FloatBits, got {other:?}"),
        }
    }

    #[test]
    fn const_eq_true_for_every_kind() {
        let (_ctx, (int_ty, uint_ty, float_ty, char_ty)) = with_fresh_ty_ctx(|c| {
            (
                c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32)),
                c.mk_ty(glyim_type::TyKind::Uint(UintTy::U32)),
                c.mk_ty(glyim_type::TyKind::Float(FloatTy::F64)),
                c.mk_ty(glyim_type::TyKind::Char),
            )
        });
        let bool_ty = _ctx.bool_ty();
        let unit_ty = _ctx.unit_ty();
        let equal_pairs = [
            (c_int(7, int_ty), c_int(7, int_ty)),
            (c_uint(7, uint_ty), c_uint(7, uint_ty)),
            (c_bool(true, bool_ty), c_bool(true, bool_ty)),
            (c_char('x', char_ty), c_char('x', char_ty)),
            (c_float(1.5, float_ty), c_float(1.5, float_ty)),
            (c_unit(unit_ty), c_unit(unit_ty)),
            (
                c_agg(vec![c_int(1, int_ty)], unit_ty),
                c_agg(vec![c_int(1, int_ty)], unit_ty),
            ),
        ];
        for (a, b) in &equal_pairs {
            assert!(const_eq(a, b), "const_eq must be true for equal {a:?}");
        }
    }

    #[test]
    fn const_eq_false_for_every_kind_mismatch() {
        let (_ctx, (int_ty, uint_ty, float_ty, char_ty)) = with_fresh_ty_ctx(|c| {
            (
                c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32)),
                c.mk_ty(glyim_type::TyKind::Uint(UintTy::U32)),
                c.mk_ty(glyim_type::TyKind::Float(FloatTy::F64)),
                c.mk_ty(glyim_type::TyKind::Char),
            )
        });
        let bool_ty = _ctx.bool_ty();
        let unit_ty = _ctx.unit_ty();
        let unequal_pairs = [
            (c_int(7, int_ty), c_int(8, int_ty)),
            (c_uint(7, uint_ty), c_uint(8, uint_ty)),
            (c_bool(true, bool_ty), c_bool(false, bool_ty)),
            (c_char('x', char_ty), c_char('y', char_ty)),
            (c_float(1.5, float_ty), c_float(2.5, float_ty)),
            (
                c_agg(vec![c_int(1, int_ty)], unit_ty),
                c_agg(vec![c_int(2, int_ty)], unit_ty),
            ),
            (
                c_agg(vec![c_int(1, int_ty)], unit_ty),
                c_agg(vec![c_int(1, int_ty), c_int(1, int_ty)], unit_ty),
            ),
            // Same kind, different type.
            (c_int(7, int_ty), c_int(7, unit_ty)),
            // Different kind, same type.
            (c_int(0, int_ty), c_uint(0, int_ty)),
        ];
        for (a, b) in &unequal_pairs {
            assert!(!const_eq(a, b), "const_eq must be false for {a:?} vs {b:?}");
        }
    }

    #[test]
    fn maps_equal_all_shapes() {
        let (_ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let k0 = LocalIdx::from_usize(0);
        let k1 = LocalIdx::from_usize(1);
        let mut a: BlockMap = FxHashMap::default();
        let mut b: BlockMap = FxHashMap::default();
        assert!(maps_equal(&a, &b));
        a.insert(k0, Some(c_int(1, int_ty)));
        assert!(!maps_equal(&a, &b));
        b.insert(k0, Some(c_int(1, int_ty)));
        assert!(maps_equal(&a, &b));
        b.insert(k0, Some(c_int(2, int_ty)));
        assert!(!maps_equal(&a, &b));
        b.insert(k0, None);
        assert!(!maps_equal(&a, &b));
        a.insert(k0, None);
        assert!(maps_equal(&a, &b));
        // Extra key only in b.
        b.insert(k1, None);
        assert!(!maps_equal(&a, &b));
        a.insert(k1, None);
        assert!(maps_equal(&a, &b));
    }

    #[test]
    fn merge_maps_unions_and_kills_conflicts() {
        let (_ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let k0 = LocalIdx::from_usize(0);
        let k1 = LocalIdx::from_usize(1);
        let k2 = LocalIdx::from_usize(2);
        let mut into: BlockMap = FxHashMap::default();
        into.insert(k0, Some(c_int(1, int_ty)));
        into.insert(k2, None);
        let mut other: BlockMap = FxHashMap::default();
        other.insert(k0, Some(c_int(1, int_ty)));
        other.insert(k1, Some(c_int(5, int_ty)));
        other.insert(k2, None);
        let merged = merge_maps(into, &other);
        assert!(const_eq(
            merged.get(&k0).unwrap().as_ref().unwrap(),
            &c_int(1, int_ty)
        ));
        assert!(const_eq(
            merged.get(&k1).unwrap().as_ref().unwrap(),
            &c_int(5, int_ty)
        ));
        assert!(merged.get(&k2).unwrap().is_none());

        let mut into2: BlockMap = FxHashMap::default();
        into2.insert(k0, Some(c_int(1, int_ty)));
        let mut other2: BlockMap = FxHashMap::default();
        other2.insert(k0, Some(c_int(2, int_ty)));
        let merged2 = merge_maps(into2, &other2);
        assert!(
            merged2.get(&k0).unwrap().is_none(),
            "conflicting constants become wild"
        );

        // Some vs None makes the result wild.
        let mut into3: BlockMap = FxHashMap::default();
        into3.insert(k0, None);
        let mut other3: BlockMap = FxHashMap::default();
        other3.insert(k0, Some(c_int(3, int_ty)));
        let merged3 = merge_maps(into3, &other3);
        assert!(merged3.get(&k0).unwrap().is_none());
    }

    #[test]
    fn operand_to_const_reads_constants_and_locals() {
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let _ = &ctx;
        let k0 = LocalIdx::from_usize(0);
        let k1 = LocalIdx::from_usize(1);
        let mut locals: BlockMap = FxHashMap::default();
        locals.insert(k0, Some(c_int(9, int_ty)));
        locals.insert(k1, None);

        assert!(matches!(
            operand_to_const(&Operand::Constant(c_int(3, int_ty)), &locals)
                .unwrap()
                .kind,
            MirConstKind::Int(3)
        ));
        assert!(matches!(
            operand_to_const(&Operand::Copy(Place::new(k0)), &locals)
                .unwrap()
                .kind,
            MirConstKind::Int(9)
        ));
        assert!(matches!(
            operand_to_const(&Operand::Move(Place::new(k0)), &locals)
                .unwrap()
                .kind,
            MirConstKind::Int(9)
        ));
        assert!(operand_to_const(&Operand::Copy(Place::new(k1)), &locals).is_none());
        assert!(
            operand_to_const(&Operand::Copy(Place::new(LocalIdx::from_usize(2))), &locals)
                .is_none()
        );
        let projected = Place {
            local: k0,
            projection: vec![ProjectionElem::Field(glyim_type::FieldIdx::from_usize(0))]
                .into_boxed_slice(),
        };
        assert!(operand_to_const(&Operand::Copy(projected), &locals).is_none());
    }

    #[test]
    fn int_binops_fold_each_operation() {
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let l = Operand::Constant(c_int(7, int_ty));
        let r = Operand::Constant(c_int(2, int_ty));
        for (op, want) in [
            (BinOp::Add, 9),
            (BinOp::Sub, 5),
            (BinOp::Mul, 14),
            (BinOp::Div, 3),
            (BinOp::Rem, 1),
        ] {
            let got = eval(&ctx, &binop(op, l.clone(), r.clone()), int_ty)
                .unwrap_or_else(|| panic!("{op:?} must fold"));
            assert_eq!(int_of(&got), want, "{op:?}");
        }
        // Non-arithmetic ops are declined.
        for op in [BinOp::And, BinOp::Or, BinOp::BitXor] {
            assert!(eval(&ctx, &binop(op, l.clone(), r.clone()), int_ty).is_none());
        }
        // Overflow declines rather than wrapping.
        let max = Operand::Constant(c_int(i128::MAX, int_ty));
        let one = Operand::Constant(c_int(1, int_ty));
        assert!(eval(&ctx, &binop(BinOp::Add, max.clone(), one.clone()), int_ty).is_none());
        let min = Operand::Constant(c_int(i128::MIN, int_ty));
        assert!(eval(&ctx, &binop(BinOp::Sub, min.clone(), one.clone()), int_ty).is_none());
        assert!(
            eval(
                &ctx,
                &binop(BinOp::Mul, max, Operand::Constant(c_int(2, int_ty))),
                int_ty
            )
            .is_none()
        );
        assert!(
            eval(
                &ctx,
                &binop(BinOp::Div, min, Operand::Constant(c_int(-1, int_ty))),
                int_ty
            )
            .is_none()
        );
    }

    #[test]
    fn uint_binops_fold_each_operation() {
        let (ctx, uint_ty) = with_fresh_ty_ctx(|c| c.mk_ty(glyim_type::TyKind::Uint(UintTy::U32)));
        let l = Operand::Constant(c_uint(7, uint_ty));
        let r = Operand::Constant(c_uint(2, uint_ty));
        for (op, want) in [
            (BinOp::Add, 9),
            (BinOp::Sub, 5),
            (BinOp::Mul, 14),
            (BinOp::Div, 3),
            (BinOp::Rem, 1),
        ] {
            let got = eval(&ctx, &binop(op, l.clone(), r.clone()), uint_ty)
                .unwrap_or_else(|| panic!("{op:?} must fold"));
            assert_eq!(uint_of(&got), want, "{op:?}");
        }
        assert!(eval(&ctx, &binop(BinOp::And, l.clone(), r.clone()), uint_ty).is_none());
        let max = Operand::Constant(c_uint(u128::MAX, uint_ty));
        let one = Operand::Constant(c_uint(1, uint_ty));
        assert!(eval(&ctx, &binop(BinOp::Add, max, one.clone()), uint_ty).is_none());
        assert!(
            eval(
                &ctx,
                &binop(BinOp::Sub, Operand::Constant(c_uint(0, uint_ty)), one),
                uint_ty
            )
            .is_none()
        );
    }

    #[test]
    fn bool_binops_fold_each_operation() {
        let (ctx, bool_ty) = with_fresh_ty_ctx(|c| c.bool_ty());
        let cases: [(bool, bool, BinOp, bool); 10] = [
            (true, true, BinOp::And, true),
            (true, false, BinOp::And, false),
            (false, false, BinOp::Or, false),
            (true, false, BinOp::Or, true),
            (true, true, BinOp::Eq, true),
            (true, false, BinOp::Eq, false),
            (true, true, BinOp::Ne, false),
            (true, false, BinOp::Ne, true),
            (false, false, BinOp::Eq, true),
            (true, true, BinOp::Or, true),
        ];
        for (lv, rv, op, want) in cases {
            let l = Operand::Constant(c_bool(lv, bool_ty));
            let r = Operand::Constant(c_bool(rv, bool_ty));
            let got =
                eval(&ctx, &binop(op, l, r), bool_ty).unwrap_or_else(|| panic!("{op:?} must fold"));
            assert_eq!(bool_of(&got), want, "{op:?} on {lv}, {rv}");
        }
        let t = Operand::Constant(c_bool(true, bool_ty));
        assert!(eval(&ctx, &binop(BinOp::Add, t.clone(), t), bool_ty).is_none());
    }

    #[test]
    fn float_binops_fold_each_operation() {
        let (ctx, float_ty) =
            with_fresh_ty_ctx(|c| c.mk_ty(glyim_type::TyKind::Float(FloatTy::F64)));
        let l = Operand::Constant(c_float(7.0, float_ty));
        let r = Operand::Constant(c_float(2.0, float_ty));
        let expected: [(BinOp, f64); 5] = [
            (BinOp::Add, 9.0),
            (BinOp::Sub, 5.0),
            (BinOp::Mul, 14.0),
            (BinOp::Div, 3.5),
            (BinOp::Lt, 0.0),
        ];
        for (op, want) in expected {
            let got = eval(&ctx, &binop(op, l.clone(), r.clone()), float_ty)
                .unwrap_or_else(|| panic!("{op:?} must fold"));
            assert_eq!(float_of(&got), want, "{op:?}");
        }
        // Comparison pairs in both directions kill every comparator mutation.
        let pairs = [(3.0_f64, 3.0_f64), (2.0_f64, 5.0_f64), (5.0_f64, 2.0_f64)];
        for (a, b) in pairs {
            let oa = Operand::Constant(c_float(a, float_ty));
            let ob = Operand::Constant(c_float(b, float_ty));
            let eq = eval(&ctx, &binop(BinOp::Eq, oa.clone(), ob.clone()), float_ty).unwrap();
            assert_eq!(float_of(&eq), if a == b { 1.0 } else { 0.0 });
            let ne = eval(&ctx, &binop(BinOp::Ne, oa.clone(), ob.clone()), float_ty).unwrap();
            assert_eq!(float_of(&ne), if a == b { 0.0 } else { 1.0 });
            let lt = eval(&ctx, &binop(BinOp::Lt, oa.clone(), ob.clone()), float_ty).unwrap();
            assert_eq!(float_of(&lt), if a < b { 1.0 } else { 0.0 });
            let gt = eval(&ctx, &binop(BinOp::Gt, oa.clone(), ob.clone()), float_ty).unwrap();
            assert_eq!(float_of(&gt), if a > b { 1.0 } else { 0.0 });
            let le = eval(&ctx, &binop(BinOp::LtEq, oa.clone(), ob.clone()), float_ty).unwrap();
            assert_eq!(float_of(&le), if a <= b { 1.0 } else { 0.0 });
            let ge = eval(&ctx, &binop(BinOp::GtEq, oa, ob), float_ty).unwrap();
            assert_eq!(float_of(&ge), if a >= b { 1.0 } else { 0.0 });
        }
        // Division by zero folds to 0.0 (documented semantics), non-zero divides.
        let zero = Operand::Constant(c_float(0.0, float_ty));
        let div_zero = eval(&ctx, &binop(BinOp::Div, l.clone(), zero), float_ty).unwrap();
        assert_eq!(float_of(&div_zero), 0.0);
        // Unsupported op on floats declines.
        assert!(eval(&ctx, &binop(BinOp::And, l, r), float_ty).is_none());
    }

    #[test]
    fn unary_ops_fold_each_type() {
        let (ctx, (int_ty, uint_ty, float_ty)) = with_fresh_ty_ctx(|c| {
            (
                c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32)),
                c.mk_ty(glyim_type::TyKind::Uint(UintTy::U32)),
                c.mk_ty(glyim_type::TyKind::Float(FloatTy::F64)),
            )
        });
        let bool_ty = ctx.bool_ty();

        let neg_int = eval(
            &ctx,
            &unop(UnOp::Neg, Operand::Constant(c_int(5, int_ty))),
            int_ty,
        )
        .unwrap();
        assert_eq!(int_of(&neg_int), -5);
        let not_int = eval(
            &ctx,
            &unop(UnOp::Not, Operand::Constant(c_int(5, int_ty))),
            int_ty,
        )
        .unwrap();
        assert_eq!(int_of(&not_int), !5i128);

        let not_uint = eval(
            &ctx,
            &unop(UnOp::Not, Operand::Constant(c_uint(5, uint_ty))),
            uint_ty,
        )
        .unwrap();
        assert_eq!(uint_of(&not_uint), !5u128);
        assert!(
            eval(
                &ctx,
                &unop(UnOp::Neg, Operand::Constant(c_uint(5, uint_ty))),
                uint_ty
            )
            .is_none()
        );

        let not_true = eval(
            &ctx,
            &unop(UnOp::Not, Operand::Constant(c_bool(true, bool_ty))),
            bool_ty,
        )
        .unwrap();
        assert!(!bool_of(&not_true));
        let not_false = eval(
            &ctx,
            &unop(UnOp::Not, Operand::Constant(c_bool(false, bool_ty))),
            bool_ty,
        )
        .unwrap();
        assert!(bool_of(&not_false));
        assert!(
            eval(
                &ctx,
                &unop(UnOp::Neg, Operand::Constant(c_bool(true, bool_ty))),
                bool_ty
            )
            .is_none()
        );

        let neg_float = eval(
            &ctx,
            &unop(UnOp::Neg, Operand::Constant(c_float(2.5, float_ty))),
            float_ty,
        )
        .unwrap();
        assert_eq!(float_of(&neg_float), -2.5);
        assert!(
            eval(
                &ctx,
                &unop(UnOp::Not, Operand::Constant(c_float(2.5, float_ty))),
                float_ty
            )
            .is_none()
        );

        // Unsupported operand kind (unit) declines.
        let unit_ty = ctx.unit_ty();
        assert!(
            eval(
                &ctx,
                &unop(UnOp::Not, Operand::Constant(c_unit(unit_ty))),
                unit_ty
            )
            .is_none()
        );
        // Deref is not folded for integers.
        assert!(
            eval(
                &ctx,
                &unop(UnOp::Deref, Operand::Constant(c_int(5, int_ty))),
                int_ty
            )
            .is_none()
        );
    }

    #[test]
    fn aggregate_and_other_rvalues() {
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let unit_ty = ctx.unit_ty();
        let c1 = Operand::Constant(c_int(1, int_ty));
        let c2 = Operand::Constant(c_int(2, int_ty));

        let tuple = Rvalue::Aggregate(AggregateKind::Tuple, vec![c1.clone(), c2.clone()]);
        let got = eval(&ctx, &tuple, int_ty).expect("tuple of constants folds");
        match &got.kind {
            MirConstKind::Aggregate(elems) => {
                assert_eq!(elems.len(), 2);
                assert_eq!(int_of(&elems[0]), 1);
                assert_eq!(int_of(&elems[1]), 2);
            }
            other => panic!("expected Aggregate, got {other:?}"),
        }

        let arr = Rvalue::Aggregate(AggregateKind::Array(int_ty), vec![c1.clone(), c2.clone()]);
        assert!(matches!(
            eval(&ctx, &arr, int_ty).unwrap().kind,
            MirConstKind::Aggregate(_)
        ));

        let empty = Rvalue::Aggregate(AggregateKind::Tuple, vec![]);
        assert!(matches!(
            eval(&ctx, &empty, unit_ty).unwrap().kind,
            MirConstKind::Unit
        ));

        // Use / Repeat / Ref / Cast / Discriminant / Len.
        assert_eq!(
            int_of(&eval(&ctx, &Rvalue::Use(c1.clone()), int_ty).unwrap()),
            1
        );
        let repeat = Rvalue::Repeat(c2.clone(), c_int(3, int_ty));
        assert_eq!(int_of(&eval(&ctx, &repeat, int_ty).unwrap()), 2);
        let place = Place::new(LocalIdx::from_usize(0));
        assert!(
            eval(
                &ctx,
                &Rvalue::Ref(place.clone(), BorrowKind::Shared),
                int_ty
            )
            .is_none()
        );
        let cast = Rvalue::Cast(CastKind::IntToInt, c1.clone(), int_ty);
        assert!(eval(&ctx, &cast, int_ty).is_none());
        assert!(eval(&ctx, &Rvalue::Discriminant(place.clone()), int_ty).is_none());
        assert!(eval(&ctx, &Rvalue::Len(place), int_ty).is_none());
    }

    #[test]
    fn evaluate_uses_local_constants_and_skips_projected() {
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let k0 = LocalIdx::from_usize(0);
        let mut locals: BlockMap = FxHashMap::default();
        locals.insert(k0, Some(c_int(11, int_ty)));
        let rv = Rvalue::Use(Operand::Copy(Place::new(k0)));
        let got = eval_with(&ctx, &rv, &locals, int_ty).unwrap();
        assert_eq!(int_of(&got), 11);
        let rv_bin = Rvalue::BinaryOp(
            BinOp::Add,
            [
                Operand::Copy(Place::new(k0)),
                Operand::Constant(c_int(1, int_ty)),
            ],
        );
        let got = eval_with(&ctx, &rv_bin, &locals, int_ty).unwrap();
        assert_eq!(int_of(&got), 12);
        // A local pinned to wild blocks the fold.
        locals.insert(k0, None);
        assert!(eval_with(&ctx, &rv, &locals, int_ty).is_none());
        assert!(eval_with(&ctx, &rv_bin, &locals, int_ty).is_none());
    }

    #[test]
    fn replace_operand_and_rvalue_report_changes() {
        let (ctx, int_ty) = with_fresh_ty_ctx(|c| {
            c.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32))
        });
        let _ = &ctx;
        let k0 = LocalIdx::from_usize(0);
        let mut locals: BlockMap = FxHashMap::default();
        locals.insert(k0, Some(c_int(4, int_ty)));
        locals.insert(LocalIdx::from_usize(1), None);

        let mut op = Operand::Copy(Place::new(k0));
        assert!(replace_operand(&mut op, &locals));
        assert!(matches!(
            op,
            Operand::Constant(MirConst {
                kind: MirConstKind::Int(4),
                ..
            })
        ));

        let mut wild_op = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
        assert!(!replace_operand(&mut wild_op, &locals));

        let mut const_op = Operand::Constant(c_int(1, int_ty));
        assert!(!replace_operand(&mut const_op, &locals));

        let projected = Operand::Copy(Place {
            local: k0,
            projection: vec![ProjectionElem::Field(glyim_type::FieldIdx::from_usize(0))]
                .into_boxed_slice(),
        });
        let mut projected_op = projected;
        assert!(!replace_operand(&mut projected_op, &locals));

        // Each Rvalue shape reports whether it rewrote anything.
        let mut rvs = vec![
            (Rvalue::Use(Operand::Copy(Place::new(k0))), true),
            (
                Rvalue::BinaryOp(
                    BinOp::Add,
                    [
                        Operand::Copy(Place::new(k0)),
                        Operand::Constant(c_int(1, int_ty)),
                    ],
                ),
                true,
            ),
            (
                Rvalue::BinaryOp(
                    BinOp::Add,
                    [
                        Operand::Constant(c_int(1, int_ty)),
                        Operand::Constant(c_int(2, int_ty)),
                    ],
                ),
                false,
            ),
            (
                Rvalue::UnaryOp(UnOp::Neg, Operand::Copy(Place::new(k0))),
                true,
            ),
            (Rvalue::Ref(Place::new(k0), BorrowKind::Shared), false),
            (
                Rvalue::Aggregate(
                    AggregateKind::Tuple,
                    vec![Operand::Constant(c_int(1, int_ty))],
                ),
                false,
            ),
            (
                Rvalue::Aggregate(AggregateKind::Tuple, vec![Operand::Copy(Place::new(k0))]),
                true,
            ),
            (Rvalue::Discriminant(Place::new(k0)), false),
            (Rvalue::Len(Place::new(k0)), false),
            (
                Rvalue::Cast(CastKind::IntToInt, Operand::Copy(Place::new(k0)), int_ty),
                true,
            ),
            (
                Rvalue::Repeat(Operand::Copy(Place::new(k0)), c_int(1, int_ty)),
                true,
            ),
        ];
        for (rv, changed) in &mut rvs {
            assert_eq!(
                replace_in_rvalue(rv, &locals),
                *changed,
                "unexpected change result for {rv:?}"
            );
        }
    }
}
