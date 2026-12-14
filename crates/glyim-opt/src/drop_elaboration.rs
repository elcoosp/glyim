//! Drop elaboration: inserts drop flags and conditional branches around `Drop` terminators.
//!
//! Plan §15.2: array drops are replaced with a loop that drops each element.
//! When an array is *incrementally* initialized (a loop that assigns elements
//! one at a time and may early-exit/panic partway), per-element drop flags
//! gate the loop so only initialized elements are dropped — otherwise a partial
//! init + unwind would double-drop / read uninitialized memory. Arrays that are
//! always initialized atomically (the common case — array literals lower to a
//! single `Aggregate` rvalue) stay on the unconditional fast path (no per-element
//! flags, no perf regression).

use rustc_hash::{FxHashMap, FxHashSet};

use glyim_core::BinOp;
use glyim_core::IndexVec;
use glyim_core::Mutability;
use glyim_core::primitives::UintTy;
use glyim_mir::*;
use glyim_span::Span;
use glyim_type::{Const, ConstKind, Ty, TyCtx, TyKind};

// -----------------------------------------------------------------------------
// Dataflow: which locals are definitely initialized at each program point.
// -----------------------------------------------------------------------------

struct MaybeInitialized {
    entry: Vec<Vec<bool>>,
}

impl MaybeInitialized {
    fn compute(body: &Body) -> Self {
        // T105-PATCHED [OPT-2]: this is a *must*-initialized analysis: a
        // local is definitely initialized at a program point only if it is
        // initialized on *every* path to that point. The previous code was
        // a union (may-analysis): a merge point saw a local as initialized
        // as soon as *one* predecessor initialized it. Then
        // `is_definitely_initialized` (which feeds the unconditional vs
        // flag-guarded `Drop` decision) returned `true` for locals that
        // were actually uninitialized on the other incoming path — the
        // exact scenario drop flags exist for. With `if c { s = make(); }`
        // and a scope-exit `Drop(s)`, the drop ran unconditionally and
        // freed garbage on the `!c` path.
        //
        // Must-analysis:
        //   * Non-entry blocks start at TOP (all `true`) and are narrowed
        //     by intersecting each predecessor's OUT.
        //   * Entry block starts with parameters as initialized and
        //     everything else false.
        //   * The worklist only ever removes `true`s (monotonically
        //     decreasing), so a single pass per change is enough.
        let num_locals = body.locals.len();
        let num_blocks = body.basic_blocks.len();
        let mut entry = vec![vec![true; num_locals]; num_blocks];
        // Entry block: params (locals 0..=arg_count) are initialized;
        // every other local is not yet initialized on entry.
        for (i, slot) in entry[0].iter_mut().enumerate() {
            *slot = i <= body.arg_count;
        }
        let mut queue = std::collections::VecDeque::new();
        let mut in_queue = vec![false; num_blocks];
        for (i, queued) in in_queue.iter_mut().enumerate() {
            queue.push_back(i);
            *queued = true;
        }
        while let Some(bb_idx) = queue.pop_front() {
            in_queue[bb_idx] = false;
            let mut cur = entry[bb_idx].clone();
            let block = &body.basic_blocks[BasicBlockIdx::from_usize(bb_idx)];
            for stmt in &block.statements {
                match &stmt.kind {
                    StatementKind::Assign(place, _) if place.projection.is_empty() => {
                        cur[place.local.to_raw() as usize] = true;
                    }
                    // `StorageLive` only marks the slot as allocated, not as
                    // holding a value: treating it as initialized made bare
                    // `Drop`s on never-assigned locals look unconditional
                    // (guarding is the whole point of this analysis).
                    StatementKind::StorageLive(_) => {}
                    StatementKind::StorageDead(local) => {
                        cur[local.to_raw() as usize] = false;
                    }
                    _ => {}
                }
            }
            for succ in super::cfg_simplify::terminator_successors(&block.terminator) {
                let succ_idx = succ.to_raw() as usize;
                if succ_idx == 0 {
                    // The entry block has no predecessors; never meet into it.
                    continue;
                }
                let succ_entry = &mut entry[succ_idx];
                let mut changed_succ = false;
                for i in 0..num_locals {
                    if succ_entry[i] && !cur[i] {
                        succ_entry[i] = false;
                        changed_succ = true;
                    }
                }
                if changed_succ && !in_queue[succ_idx] {
                    in_queue[succ_idx] = true;
                    queue.push_back(succ_idx);
                }
            }
        }
        MaybeInitialized { entry }
    }

    fn is_definitely_initialized(&self, block: BasicBlockIdx, local: LocalIdx) -> bool {
        self.entry[block.to_raw() as usize][local.to_raw() as usize]
    }
}

// -----------------------------------------------------------------------------
// Drop flags
// -----------------------------------------------------------------------------

struct DropFlags {
    flag_for_local: Vec<Option<LocalIdx>>,
    /// For arrays that are incrementally initialized via a loop (plan §15.2):
    /// map `arr_local -> (flag_array_local, len)`. The flag array is a
    /// `bool[len]` local; element `i` is set when `arr[i]` is assigned and
    /// consulted when dropping element `i`.
    per_element: FxHashMap<LocalIdx, (LocalIdx, u64)>,
}

impl DropFlags {
    fn new(ctx: &TyCtx, body: &Body, _analysis: &MaybeInitialized) -> Self {
        let mut flags = vec![None; body.locals.len()];
        let mut per_element: FxHashMap<LocalIdx, (LocalIdx, u64)> = FxHashMap::default();

        // Detect arrays built element-by-element via a loop: any assignment
        // `arr[i] = ...` (a `ProjectionElem::Index` onto the array local).
        // Atomic array literals lower to a single `Aggregate` rvalue and never
        // produce such assignments, so they stay on the fast path.
        //
        // A leading `Deref` (e.g. `*p[i] = x` where `p: &mut [T; N]`) is still
        // an element-wise assignment to the array behind the reference, so we
        // key on the place's base local (the local the projection is rooted at,
        // after stripping a leading `Deref`) — that is `place.local` itself.
        let mut loop_built: FxHashSet<LocalIdx> = FxHashSet::default();
        for block in body.basic_blocks.iter() {
            for stmt in &block.statements {
                if let StatementKind::Assign(place, _) = &stmt.kind {
                    let has_index = place
                        .projection
                        .iter()
                        .any(|p| matches!(p, ProjectionElem::Index(_)));
                    if has_index && ctx.needs_drop(place.ty(ctx, &body.locals)) {
                        loop_built.insert(place.local);
                    }
                }
            }
        }

        for (local, decl) in body.locals.iter_enumerated() {
            if !ctx.needs_drop(decl.ty) {
                continue;
            }
            if let TyKind::Array(_, count) = ctx.ty_kind(decl.ty) {
                let len = match &count.kind {
                    ConstKind::Uint(n) => *n as u64,
                    ConstKind::Int(n) if *n >= 0 => *n as u64,
                    _ => 0,
                };
                if len > 0 && loop_built.contains(&local) {
                    per_element.insert(local, (LocalIdx::from_usize(0), len));
                    continue;
                }
            }
            flags[local.to_raw() as usize] = Some(LocalIdx::from_usize(0));
        }
        DropFlags {
            flag_for_local: flags,
            per_element,
        }
    }

    fn create_flags(&mut self, ctx: &TyCtx, body: &mut Body) {
        for flag_opt in &mut self.flag_for_local {
            if flag_opt.is_some() {
                let flag_local = body.locals.push(LocalDecl {
                    ty: ctx.bool_ty(),
                    mutability: Mutability::Mut,
                    source_info: SourceInfo::new(Span::DUMMY),
                });
                *flag_opt = Some(flag_local);
                let entry_block = &mut body.basic_blocks[BasicBlockIdx::from_usize(0)];
                entry_block.statements.insert(
                    0,
                    Statement {
                        kind: StatementKind::StorageLive(flag_local),
                        source_info: SourceInfo::new(Span::DUMMY),
                    },
                );
                let init = Statement {
                    kind: StatementKind::Assign(
                        Place::new(flag_local),
                        Rvalue::Use(Operand::Constant(MirConst {
                            kind: MirConstKind::Bool(false),
                            ty: ctx.bool_ty(),
                            span: Span::DUMMY,
                        })),
                    ),
                    source_info: SourceInfo::new(Span::DUMMY),
                };
                entry_block.statements.insert(1, init);
            }
        }

        // Per-element flag arrays for incrementally-initialized arrays (§15.2).
        for (flag_arr, len) in self.per_element.values_mut() {
            let len = *len;
            if len == 0 {
                continue;
            }
            let usize_ty = ctx.mk_ty(TyKind::Uint(UintTy::Usize));
            let flag_arr_ty = ctx.mk_ty(TyKind::Array(
                ctx.bool_ty(),
                Const {
                    kind: ConstKind::Uint(len.into()),
                    ty: usize_ty,
                },
            ));
            let flag_arr_local = body.locals.push(LocalDecl {
                ty: flag_arr_ty,
                mutability: Mutability::Mut,
                source_info: SourceInfo::new(Span::DUMMY),
            });
            *flag_arr = flag_arr_local;
            let entry_block = &mut body.basic_blocks[BasicBlockIdx::from_usize(0)];
            entry_block.statements.insert(
                0,
                Statement {
                    kind: StatementKind::StorageLive(flag_arr_local),
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            );
            let bool_ty = ctx.bool_ty();
            let false_elems: Vec<Operand> = (0..len)
                .map(|_| {
                    Operand::Constant(MirConst {
                        kind: MirConstKind::Bool(false),
                        ty: bool_ty,
                        span: Span::DUMMY,
                    })
                })
                .collect();
            let init = Statement {
                kind: StatementKind::Assign(
                    Place::new(flag_arr_local),
                    Rvalue::Aggregate(AggregateKind::Array(bool_ty), false_elems),
                ),
                source_info: SourceInfo::new(Span::DUMMY),
            };
            entry_block.statements.insert(1, init);
        }
    }

    fn get_flag(&self, local: LocalIdx) -> Option<LocalIdx> {
        let idx = local.to_raw() as usize;
        if idx < self.flag_for_local.len() {
            self.flag_for_local[idx]
        } else {
            None
        }
    }

    fn set_flag_stmt(flag: LocalIdx, value: bool, span: Span, ctx: &TyCtx) -> Statement {
        Statement {
            kind: StatementKind::Assign(
                Place::new(flag),
                Rvalue::Use(Operand::Constant(MirConst {
                    kind: MirConstKind::Bool(value),
                    ty: ctx.bool_ty(),
                    span,
                })),
            ),
            source_info: SourceInfo::new(span),
        }
    }

    /// Set a per-element flag: `flag_arr[idx_local] = value`.
    fn set_flag_stmt_indexed(
        flag_arr: LocalIdx,
        idx_local: LocalIdx,
        value: bool,
        span: Span,
        ctx: &TyCtx,
    ) -> Statement {
        Statement {
            kind: StatementKind::Assign(
                Place {
                    local: flag_arr,
                    projection: vec![ProjectionElem::Index(idx_local)].into_boxed_slice(),
                },
                Rvalue::Use(Operand::Constant(MirConst {
                    kind: MirConstKind::Bool(value),
                    ty: ctx.bool_ty(),
                    span,
                })),
            ),
            source_info: SourceInfo::new(span),
        }
    }
}

// -----------------------------------------------------------------------------
// Main transformation
// -----------------------------------------------------------------------------

pub(crate) fn run(ctx: &TyCtx, body: &mut Body) {
    // `ctx` is the shared type context: read-only for the queries and
    // `mk_ty`-interning for the flag-array types (§15.2) — `TyCtx::mk_ty`
    // interns into the same shared arena the mutable view allocates
    // through, so no frozen snapshot is needed.
    let analysis = MaybeInitialized::compute(body);
    let mut flags = DropFlags::new(ctx, body, &analysis);
    flags.create_flags(ctx, body);

    // Insert flag-setting after assignments.
    for block_idx in 0..body.basic_blocks.len() {
        let block = &mut body.basic_blocks[BasicBlockIdx::from_usize(block_idx)];
        let mut new_stmts = Vec::new();
        for stmt in block.statements.drain(..) {
            let span = stmt.source_info.span;
            let mut is_assign_to_local = false;
            if let StatementKind::Assign(place, _) = &stmt.kind {
                is_assign_to_local = place.projection.is_empty();
            }
            let mut local = None;
            if is_assign_to_local {
                if let StatementKind::Assign(place, _) = &stmt.kind {
                    local = Some(place.local);
                }
            }
            // §15.2: decide the per-element flag statement from the
            // *original* statement before it is moved into `new_stmts`.
            // The previous re-inspection via `new_stmts.last().unwrap()`
            // also saw the optional plain-flag statement pushed below
            // (whenever the assigned local had a whole-value drop flag),
            // making the branch's meaning depend on push order; computing
            // the statement up front keeps the branch total (no unwrap)
            // and the emitted order fixed: original stmt, plain flag,
            // per-element flag.
            let element_flag = match &stmt.kind {
                StatementKind::Assign(place, _) => match flags.per_element.get(&place.local) {
                    Some((flag_arr, _)) => {
                        match place
                            .projection
                            .iter()
                            .find(|p| matches!(p, ProjectionElem::Index(_)))
                        {
                            Some(ProjectionElem::Index(idx_local)) => {
                                Some(DropFlags::set_flag_stmt_indexed(
                                    *flag_arr, *idx_local, true, span, ctx,
                                ))
                            }
                            _ => None,
                        }
                    }
                    None => None,
                },
                _ => None,
            };
            // A move OUT of a loop-built array element (`s = Move(arr[i])`)
            // clears that element's flag, or the scope-exit drop loop would
            // drop the moved-out element a second time (double-drop).
            let moved_element_flag = match &stmt.kind {
                StatementKind::Assign(_, rvalue) => moved_element_of(rvalue, &flags.per_element)
                    .map(|(flag_arr, idx_local)| {
                        DropFlags::set_flag_stmt_indexed(flag_arr, idx_local, false, span, ctx)
                    }),
                _ => None,
            };
            new_stmts.push(stmt);
            if let Some(local) = local {
                if let Some(flag) = flags.get_flag(local) {
                    new_stmts.push(DropFlags::set_flag_stmt(flag, true, span, ctx));
                }
            }
            if let Some(flag_stmt) = element_flag {
                new_stmts.push(flag_stmt);
            }
            if let Some(flag_stmt) = moved_element_flag {
                new_stmts.push(flag_stmt);
            }
        }
        block.statements = new_stmts;
    }

    // Transform Drop terminators.
    //
    // Layout: the transformed OLD blocks keep their original indices
    // (0..old_count); any appended blocks (array-drop loop / flag guards) are
    // pushed AFTER them at `old_count..`. Because old indices are preserved
    // (identity) and appended blocks are emitted with their final indices,
    // NO terminator remapping is needed at all. The previous code interleaved
    // appended blocks between the copied old ones and then ran
    // `remap_terminator` over everything, which (a) mis-translated the
    // appended blocks' own low-index edges and (b) mapped old→new edges that
    // were already final — corrupting the CFG for every array drop (MIR-10).
    let old_count = body.basic_blocks.len();
    let mut new_blocks: Vec<BasicBlockData> = Vec::with_capacity(old_count);
    // Reserve indices 0..old_count with placeholders; appended blocks land at
    // `old_count..` as `new_blocks.len()` grows during emission.
    let placeholder = BasicBlockData {
        statements: Vec::new(),
        terminator: Terminator {
            kind: TerminatorKind::Unreachable,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    for _ in 0..old_count {
        new_blocks.push(placeholder.clone());
    }

    for (old_idx, old_block) in body.basic_blocks.iter().enumerate() {
        let old_bb = BasicBlockIdx::from_usize(old_idx);
        let terminator = &old_block.terminator;

        let new_term = match &terminator.kind {
            TerminatorKind::Drop { place, target } => {
                let ty = place.ty(ctx, &body.locals);
                if !ctx.needs_drop(ty) {
                    TerminatorKind::Goto { target: *target }
                } else if let TyKind::Array(_elem_ty, count) = ctx.ty_kind(ty) {
                    let len = match &count.kind {
                        ConstKind::Uint(n) => *n as u64,
                        ConstKind::Int(n) if *n >= 0 => *n as u64,
                        _ => 0,
                    };
                    if len == 0 {
                        TerminatorKind::Goto { target: *target }
                    } else {
                        let per_element = flags.per_element.get(&place.local).copied();
                        let idx_local = body.locals.push(LocalDecl {
                            ty: count.ty,
                            mutability: Mutability::Mut,
                            source_info: SourceInfo::new(terminator.source_info.span),
                        });
                        let idx_place = Place::new(idx_local);
                        emit_array_drop_loop(
                            ctx,
                            place,
                            *target,
                            terminator.source_info.clone(),
                            &mut new_blocks,
                            per_element,
                            count.ty,
                            idx_local,
                            idx_place,
                            len,
                        )
                    }
                } else if place.projection.is_empty() {
                    let local = place.local;
                    let definitely_init = analysis.is_definitely_initialized(old_bb, local);
                    if definitely_init {
                        TerminatorKind::Drop {
                            place: place.clone(),
                            target: *target,
                        }
                    } else if let Some(flag_local) = flags.get_flag(local) {
                        let drop_block_idx = new_blocks.len();
                        let drop_block = BasicBlockIdx::from_usize(drop_block_idx);
                        let clear_flag = DropFlags::set_flag_stmt(
                            flag_local,
                            false,
                            terminator.source_info.span,
                            ctx,
                        );
                        let drop_block_data = BasicBlockData {
                            statements: vec![clear_flag],
                            terminator: Terminator {
                                kind: TerminatorKind::Drop {
                                    place: place.clone(),
                                    target: *target,
                                },
                                source_info: terminator.source_info.clone(),
                            },
                        };
                        new_blocks.push(drop_block_data);
                        TerminatorKind::SwitchInt {
                            discr: Operand::Copy(Place::new(flag_local)),
                            switch_ty: ctx.bool_ty(),
                            targets: SwitchTargets::if_switch(drop_block, *target),
                        }
                    } else {
                        TerminatorKind::Drop {
                            place: place.clone(),
                            target: *target,
                        }
                    }
                } else {
                    TerminatorKind::Drop {
                        place: place.clone(),
                        target: *target,
                    }
                }
            }
            _ => terminator.kind.clone(),
        };

        // Old block `old_idx` keeps its index (`0..old_count`); overwrite its
        // placeholder. Appended blocks emitted above already occupy the tail.
        new_blocks[old_idx] = BasicBlockData {
            statements: old_block.statements.clone(),
            terminator: Terminator {
                kind: new_term,
                source_info: terminator.source_info.clone(),
            },
        };
    }

    body.basic_blocks = IndexVec::from_vec(new_blocks);
}

/// Find a `Move` operand that reads a loop-built array element
/// (`Move(arr[i])` where `arr` has per-element flags): returns
/// `(flag_array_local, index_local)` so the caller can clear the flag.
fn moved_element_of(
    rvalue: &Rvalue,
    per_element: &FxHashMap<LocalIdx, (LocalIdx, u64)>,
) -> Option<(LocalIdx, LocalIdx)> {
    fn from_operand(
        op: &Operand,
        per_element: &FxHashMap<LocalIdx, (LocalIdx, u64)>,
    ) -> Option<(LocalIdx, LocalIdx)> {
        if let Operand::Move(place) = op {
            let (flag_arr, _) = *per_element.get(&place.local)?;
            for p in &place.projection {
                if let ProjectionElem::Index(idx) = p {
                    return Some((flag_arr, *idx));
                }
            }
        }
        None
    }
    match rvalue {
        Rvalue::Use(op)
        | Rvalue::UnaryOp(_, op)
        | Rvalue::Cast(_, op, _)
        | Rvalue::Repeat(op, _) => from_operand(op, per_element),
        Rvalue::BinaryOp(_, ops) => ops.iter().find_map(|o| from_operand(o, per_element)),
        Rvalue::Aggregate(_, ops) => ops.iter().find_map(|o| from_operand(o, per_element)),
        Rvalue::Ref(_, _) | Rvalue::Discriminant(_) | Rvalue::Len(_) => None,
    }
}

/// Emit the array-drop loop for a `Drop` on an array place.
///
/// `per_element` is `Some((flag_arr, len))` when the array is incrementally
/// initialized (plan §15.2): each element is dropped only if its per-element
/// flag is set. When `None`, the array is always fully initialized and we drop
/// every element unconditionally (the fast path).
fn emit_array_drop_loop(
    ctx: &TyCtx,
    place: &Place,
    target: BasicBlockIdx,
    span: SourceInfo,
    new_blocks: &mut Vec<BasicBlockData>,
    per_element: Option<(LocalIdx, u64)>,
    count_ty: Ty,
    idx_local: LocalIdx,
    idx_place: Place,
    len: u64,
) -> TerminatorKind {
    // Block layout (push order MUST match these indices):
    //   init, cond, body, [drop_elem], exit
    // The per-element path inserts `drop_elem` between body and exit;
    // precomputing indices without it (the original layout) pointed
    // cond's edges at the wrong blocks and looped forever on
    // loop-built arrays (drop_elem looped to cond with no decrement).
    let init_block_idx = new_blocks.len();
    let init_block = BasicBlockIdx::from_usize(init_block_idx);
    let cond_block_idx = init_block_idx + 1;
    let cond_block = BasicBlockIdx::from_usize(cond_block_idx);
    let body_block_idx = cond_block_idx + 1;
    let body_block = BasicBlockIdx::from_usize(body_block_idx);
    let drop_elem_block_idx = body_block_idx + 1;
    let drop_elem_block = BasicBlockIdx::from_usize(drop_elem_block_idx);
    let exit_block_idx = drop_elem_block_idx + usize::from(per_element.is_some());
    let exit_block = BasicBlockIdx::from_usize(exit_block_idx);

    let init_block_data = BasicBlockData {
        statements: vec![Statement {
            kind: StatementKind::Assign(
                idx_place.clone(),
                Rvalue::Use(Operand::Constant(MirConst {
                    kind: MirConstKind::Uint(len.into()),
                    ty: count_ty,
                    span: span.span,
                })),
            ),
            source_info: span.clone(),
        }],
        terminator: Terminator {
            kind: TerminatorKind::Goto { target: cond_block },
            source_info: span.clone(),
        },
    };
    new_blocks.push(init_block_data);

    let cond_block_data = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::SwitchInt {
                discr: Operand::Copy(idx_place.clone()),
                switch_ty: count_ty,
                targets: SwitchTargets::new(vec![(0, exit_block)].into_boxed_slice(), body_block),
            },
            source_info: span.clone(),
        },
    };
    new_blocks.push(cond_block_data);

    let dec_stmt = Statement {
        kind: StatementKind::Assign(
            idx_place.clone(),
            Rvalue::binary_op(
                BinOp::Sub,
                Operand::Copy(idx_place.clone()),
                Operand::Constant(MirConst {
                    kind: MirConstKind::Uint(1),
                    ty: count_ty,
                    span: span.span,
                }),
            ),
        ),
        source_info: span.clone(),
    };
    // T184-PATCHED [OPT-3]: append the element index to the *original*
    // place's projections instead of dropping them. For a projected place
    // like `x.0` (a struct field of array type), the previous code
    // dropped the `Field(0)` projection and generated
    // `x[idx]` — indexing the struct as if it were an array. Any drop
    // glue that ever reached this path (e.g. from a struct whose field
    // is `[String; N]`) elaborated to the wrong address.
    let elem_place = Place {
        local: place.local,
        projection: place
            .projection
            .iter()
            .cloned()
            .chain(std::iter::once(ProjectionElem::Index(idx_local)))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    };

    if let Some((flag_arr, _)) = per_element {
        let flag_elem_place = Place {
            local: flag_arr,
            projection: vec![ProjectionElem::Index(idx_local)].into_boxed_slice(),
        };
        let body_block_data = BasicBlockData {
            statements: vec![dec_stmt],
            terminator: Terminator {
                kind: TerminatorKind::SwitchInt {
                    discr: Operand::Copy(flag_elem_place),
                    switch_ty: ctx.bool_ty(),
                    targets: SwitchTargets::if_switch(drop_elem_block, cond_block),
                },
                source_info: span.clone(),
            },
        };
        new_blocks.push(body_block_data);

        let drop_elem_data = BasicBlockData {
            statements: vec![],
            terminator: Terminator {
                kind: TerminatorKind::Drop {
                    place: elem_place,
                    target: cond_block,
                },
                source_info: span.clone(),
            },
        };
        new_blocks.push(drop_elem_data);
    } else {
        let body_block_data = BasicBlockData {
            statements: vec![dec_stmt],
            terminator: Terminator {
                kind: TerminatorKind::Drop {
                    place: elem_place,
                    target: cond_block,
                },
                source_info: span.clone(),
            },
        };
        new_blocks.push(body_block_data);
    }

    let exit_block_data = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Goto { target },
            source_info: span.clone(),
        },
    };
    new_blocks.push(exit_block_data);

    TerminatorKind::Goto { target: init_block }
}

// (no standalone `needs_drop` here — it is the shared `TyCtx::needs_drop`)
