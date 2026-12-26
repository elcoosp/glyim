//! The Datalog-style reference borrowck core (plan §6 M4.11 / §5.3 CO-10).
//!
//! The "slow-but-obviously-correct" third of M4.11: the same rules
//! [`crate::check_borrows`] enforces, restated as flat facts over plain
//! nested `Vec<bool>` grids and recomputed by full sweeps until nothing
//! changes. Nothing here is optimized on purpose — no bitsets, no RPO
//! worklists, no caches — so a divergence from production is a semantic
//! signal, never a shared-optimization artifact. The rule table mirrored
//! (each is re-derived naively below, not called from production):
//!
//! 1. **Loans** are the `Rvalue::Ref` assignments: `(dest, borrowed_place,
//!    kind, creation_point)`.
//! 2. **Liveness** is the classic backward may-liveness fixpoint:
//!    `live_in(b) = uses(b) ∪ (live_out(b) − defs(b))`,
//!    `live_out(b) = ∪ live_in(succs(b))`, with per-statement backward
//!    scans inside each block (`Assign` kills its destination local after
//!    generating the rvalue reads; `StorageDead` kills its local;
//!    terminator reads belong to the block summary, not the terminator
//!    point).
//! 3. **Activity**: a loan is active at a point iff its destination local
//!    is live there.
//! 4. **Two-phase reservation** (may-analysis, any predecessor path):
//!    a reservation born after the creating statement dies at the first
//!    read of the reference local and propagates to successors only while
//!    *some* predecessor still exits reserved.
//! 5. **Conflicts** (one per `(access, active loan)` pair, production's
//!    exact counting): borrow-creation uses `conflicts_with_active`
//!    (shared+shared legal, two-phase reservation acts shared, everything
//!    else conflicts); reads conflict with live `Mut`/`Unique` loans not
//!    in reservation; writes (assign destinations, `Call` destinations,
//!    `Drop` places) conflict with any live loan. Place overlap is the
//!    projection-prefix table: same local, equal field/variant chains
//!    continue, provably disjoint fields/variants/constant indexes stop,
//!    everything else conservatively overlaps.

use glyim_mir::{
    BasicBlockIdx, Body, BorrowKind, Operand, Place, ProjectionElem, Rvalue, StatementKind,
    TerminatorKind,
};

/// A loan fact: `ref(dest) := &kind place` created at `(block, stmt)`.
struct LoanFact {
    dest: usize,
    borrowed_place: Place,
    kind: BorrowKind,
    two_phase: bool,
    created_block: usize,
    created_stmt: usize,
}

/// Whether `place` is an access through `loan`'s own reference
/// (`v[Deref]...`): a use of the loan, never a conflict with it.
fn accesses_through_loan(place: &Place, loan: &LoanFact) -> bool {
    place.local.to_raw() as usize == loan.dest
        && matches!(place.projection.first(), Some(ProjectionElem::Deref))
}

/// The reference core over one MIR body.
pub struct ReferenceBorrowck<'a> {
    body: &'a Body,
}

impl<'a> ReferenceBorrowck<'a> {
    /// Bind the core to a body; all facts are derived lazily per query.
    pub fn new(body: &'a Body) -> Self {
        Self { body }
    }

    /// Number of conflict errors the core derives — the same
    /// one-per-`(access, active loan)` counting production uses.
    pub fn conflict_count(&self) -> usize {
        let loans = self.loans();
        let live = self.liveness();
        let mut count = 0;

        for (block_idx, block) in self.body.basic_blocks.iter_enumerated() {
            let b = block_idx.to_raw() as usize;
            let n = block.statements.len();

            for (stmt_idx, stmt) in block.statements.iter().enumerate() {
                let active: Vec<&LoanFact> = self.active_at(&loans, &live, b, stmt_idx);
                match &stmt.kind {
                    StatementKind::Assign(dest, Rvalue::Ref(borrowed, kind)) => {
                        for loan in &active {
                            if !places_overlap(borrowed, &loan.borrowed_place) {
                                continue;
                            }
                            let in_reservation =
                                loan.two_phase && self.in_reservation(loan, b, stmt_idx);
                            if conflicts_with_active(&loan.kind, kind, in_reservation) {
                                count += 1;
                            }
                        }
                        let _ = dest;
                    }
                    StatementKind::Assign(dest, rvalue) => {
                        // (a) reads of mutably-borrowed places
                        for read in rvalue_reads(rvalue) {
                            for loan in &active {
                                if accesses_through_loan(&read, loan) {
                                    continue;
                                }
                                if !places_overlap(&read, &loan.borrowed_place) {
                                    continue;
                                }
                                let in_reservation =
                                    loan.two_phase && self.in_reservation(loan, b, stmt_idx);
                                if matches!(loan.kind, BorrowKind::Mut { .. } | BorrowKind::Unique)
                                    && !in_reservation
                                {
                                    count += 1;
                                }
                            }
                        }
                        // (b) writes to any borrowed place (no reservation grace);
                        // the FULL destination place (with projections) is compared.
                        for loan in &active {
                            if accesses_through_loan(dest, loan) {
                                continue;
                            }
                            if places_overlap(dest, &loan.borrowed_place) {
                                count += 1;
                            }
                        }
                    }
                    StatementKind::StorageLive(_)
                    | StatementKind::StorageDead(_)
                    | StatementKind::Nop => {}
                }
            }

            // Terminator point: activity from the block's live-out.
            let active: Vec<&LoanFact> = self.active_at(&loans, &live, b, n);
            for read in terminator_reads(&block.terminator.kind) {
                for loan in &active {
                    if accesses_through_loan(&read, loan) {
                        continue;
                    }
                    if !places_overlap(&read, &loan.borrowed_place) {
                        continue;
                    }
                    let in_reservation = loan.two_phase && self.in_reservation(loan, b, n);
                    if matches!(loan.kind, BorrowKind::Mut { .. } | BorrowKind::Unique)
                        && !in_reservation
                    {
                        count += 1;
                    }
                }
            }
            for write in terminator_writes(&block.terminator.kind) {
                for loan in &active {
                    if accesses_through_loan(&write, loan) {
                        continue;
                    }
                    if places_overlap(&write, &loan.borrowed_place) {
                        count += 1;
                    }
                }
            }
        }

        count
    }

    // -- fact derivation ----------------------------------------------------

    /// Loans: one fact per `Assign(_, Ref)` in statement order.
    fn loans(&self) -> Vec<LoanFact> {
        let mut loans = Vec::new();
        for (block_idx, block) in self.body.basic_blocks.iter_enumerated() {
            for (stmt_idx, stmt) in block.statements.iter().enumerate() {
                if let StatementKind::Assign(_, Rvalue::Ref(borrowed, kind)) = &stmt.kind {
                    let two_phase = matches!(
                        kind,
                        BorrowKind::Mut {
                            allow_two_phase_borrow: true,
                        }
                    );
                    loans.push(LoanFact {
                        dest: stmt_assign_dest_local(stmt).unwrap_or(0),
                        borrowed_place: borrowed.clone(),
                        kind: *kind,
                        two_phase,
                        created_block: block_idx.to_raw() as usize,
                        created_stmt: stmt_idx,
                    });
                }
            }
        }
        loans
    }

    /// Locals live immediately *before* each point, as
    /// `live[b][p]` with `p < n` = before statement `p` and `p == n` =
    /// the block-exit point (= the block's live-out). Full-sweep backward
    /// fixpoint over `Vec<bool>` grids — deliberately not a worklist.
    fn liveness(&self) -> Vec<Vec<Vec<bool>>> {
        let num_blocks = self.body.basic_blocks.len();
        let num_locals = self.body.locals.len().max(1);
        let mut live_in = vec![vec![false; num_locals]; num_blocks];
        let mut live_out = vec![vec![false; num_locals]; num_blocks];
        let (uses, defs) = self.block_use_def();

        // Naive full-sweep iteration until nothing changes.
        loop {
            let mut changed = false;
            for b in 0..num_blocks {
                let mut out = vec![false; num_locals];
                for succ in successors(b, self.body) {
                    for l in 0..num_locals {
                        if live_in[succ][l] {
                            out[l] = true;
                        }
                    }
                }
                let mut ins = uses[b].clone();
                for l in 0..num_locals {
                    if out[l] && !defs[b][l] {
                        ins[l] = true;
                    }
                }
                if ins != live_in[b] || out != live_out[b] {
                    live_in[b] = ins;
                    live_out[b] = out;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // Per-point backward scan inside each block.
        let mut live = Vec::with_capacity(num_blocks);
        for (block_idx, block) in self.body.basic_blocks.iter_enumerated() {
            let b = block_idx.to_raw() as usize;
            let n = block.statements.len();
            let mut points = vec![vec![false; num_locals]; n + 1];
            points[n].clone_from(&live_out[b]);
            for p in (0..n).rev() {
                let mut cur = points[p + 1].clone();
                // Kill first (the write happens after the rvalue reads).
                match &block.statements[p].kind {
                    StatementKind::Assign(place, _) => {
                        // A projected write reads its base local; only a
                        // whole-local write kills it.
                        cur[place.local.to_raw() as usize] = !place.projection.is_empty();
                    }
                    StatementKind::StorageDead(local) => {
                        cur[local.to_raw() as usize] = false;
                    }
                    StatementKind::StorageLive(_) | StatementKind::Nop => {}
                }
                for read in statement_reads(&block.statements[p].kind) {
                    cur[read.local.to_raw() as usize] = true;
                }
                points[p] = cur;
            }
            live.push(points);
        }
        live
    }

    /// Block-level uses (upward-exposed reads: rvalue reads before the
    /// block's own defs, then terminator reads) and defs (assign
    /// destinations, then `Call` destinations).
    fn block_use_def(&self) -> (Vec<Vec<bool>>, Vec<Vec<bool>>) {
        let num_blocks = self.body.basic_blocks.len();
        let num_locals = self.body.locals.len().max(1);
        let mut uses = vec![vec![false; num_locals]; num_blocks];
        let mut defs = vec![vec![false; num_locals]; num_blocks];
        for (block_idx, block) in self.body.basic_blocks.iter_enumerated() {
            let b = block_idx.to_raw() as usize;
            for stmt in &block.statements {
                if let StatementKind::Assign(place, rvalue) = &stmt.kind {
                    for read in rvalue_reads(rvalue) {
                        let l = read.local.to_raw() as usize;
                        if !defs[b][l] {
                            uses[b][l] = true;
                        }
                    }
                    if place.projection.is_empty() {
                        defs[b][place.local.to_raw() as usize] = true;
                    } else if !defs[b][place.local.to_raw() as usize] {
                        // Projected write: the base local is read (only an
                        // upward-exposed read counts in the summary).
                        uses[b][place.local.to_raw() as usize] = true;
                    }
                }
            }
            for read in terminator_reads(&block.terminator.kind) {
                let l = read.local.to_raw() as usize;
                if !defs[b][l] {
                    uses[b][l] = true;
                }
            }
            if let TerminatorKind::Call { destination, .. } = &block.terminator.kind {
                defs[b][destination.local.to_raw() as usize] = true;
            }
        }
        (uses, defs)
    }

    /// Loans held by a local at `point` in `block`: the loans it directly
    /// holds plus those reachable by walking backwards through whole-place
    /// `dest = Move(src)` / `dest = Copy(src)` assignments (the reference
    /// moved between locals keeps its loan). Naive per-query re-derivation,
    /// mirroring production's `active_loan_indices`.
    fn held_by(&self, loans: &[LoanFact], block: usize, point: usize, local: usize) -> Vec<usize> {
        let block_data = &self.body.basic_blocks[BasicBlockIdx::from_usize(block)];
        let mut held = Vec::new();
        let mut seen = vec![false; self.body.locals.len().max(1)];
        let mut frontier = vec![local];
        while let Some(cur) = frontier.pop() {
            if cur >= seen.len() || seen[cur] {
                continue;
            }
            seen[cur] = true;
            for (idx, loan) in loans.iter().enumerate() {
                if loan.dest == cur && !held.contains(&idx) {
                    held.push(idx);
                }
            }
            // Most recent write to `cur` before `point`.
            for stmt in block_data.statements[..point].iter().rev() {
                if let StatementKind::Assign(place, rvalue) = &stmt.kind
                    && place.local.to_raw() as usize == cur
                    && place.projection.is_empty()
                {
                    if let Rvalue::Use(Operand::Move(p) | Operand::Copy(p)) = rvalue
                        && p.projection.is_empty()
                    {
                        frontier.push(p.local.to_raw() as usize);
                    }
                    break;
                }
            }
        }
        held
    }

    /// Loans active at `(block, point)`: held by any local live there.
    fn active_at<'f>(
        &self,
        loans: &'f [LoanFact],
        live: &[Vec<Vec<bool>>],
        block: usize,
        point: usize,
    ) -> Vec<&'f LoanFact> {
        let mut active = Vec::new();
        for (local, &is_live) in live[block][point].iter().enumerate() {
            if !is_live {
                continue;
            }
            for idx in self.held_by(loans, block, point, local) {
                if !active
                    .iter()
                    .any(|l: &&LoanFact| std::ptr::eq(*l, &loans[idx]))
                {
                    active.push(&loans[idx]);
                }
            }
        }
        active
    }

    /// Two-phase reservation at `(block, point)` for one loan: forward
    /// may-propagation from the creation point, killed by reads of the
    /// reference local, joining at join points by *some*-predecessor
    /// (mirrors production's entry-reserved recomputation).
    fn in_reservation(&self, loan: &LoanFact, block: usize, point: usize) -> bool {
        let num_blocks = self.body.basic_blocks.len();
        let mut reserved = vec![Vec::new(); num_blocks]; // per-block point grids
        let mut exit_reserved = vec![false; num_blocks];

        // Seed: creation block, from the statement after the loan.
        {
            let n = self.body.basic_blocks[BasicBlockIdx::from_usize(loan.created_block)]
                .statements
                .len();
            let mut grid = vec![false; n + 1];
            let mut current = true;
            for p in loan.created_stmt + 1..=n {
                // The reservation holds AT the point of the activating read
                // (production inserts the bit before the kill); the read
                // only ends the reservation for later points.
                grid[p] = current;
                if p < n {
                    if let StatementKind::Assign(_, rvalue) = &self.body.basic_blocks
                        [BasicBlockIdx::from_usize(loan.created_block)]
                    .statements[p]
                        .kind
                    {
                        if rvalue_reads(rvalue)
                            .iter()
                            .any(|pl| pl.local.to_raw() as usize == loan.dest)
                        {
                            current = false;
                        }
                    }
                }
            }
            reserved[loan.created_block] = grid;
            exit_reserved[loan.created_block] = current;
        }

        // Full-sweep forward fixpoint (entry = ANY reserved predecessor exit).
        loop {
            let mut changed = false;
            for b in 0..num_blocks {
                if b == loan.created_block {
                    continue;
                }
                let entry = predecessors(b, self.body).iter().any(|p| exit_reserved[*p]);
                let n = self.body.basic_blocks[BasicBlockIdx::from_usize(b)]
                    .statements
                    .len();
                let mut grid = vec![false; n + 1];
                let mut current = entry;
                for p in 0..=n {
                    // Same insert-before-kill order as the seeding transfer.
                    grid[p] = current;
                    if p < n {
                        if let StatementKind::Assign(_, rvalue) =
                            &self.body.basic_blocks[BasicBlockIdx::from_usize(b)].statements[p].kind
                        {
                            if rvalue_reads(rvalue)
                                .iter()
                                .any(|pl| pl.local.to_raw() as usize == loan.dest)
                            {
                                current = false;
                            }
                        }
                    }
                }
                if grid != reserved[b] || entry != exit_reserved[b] {
                    reserved[b] = grid;
                    exit_reserved[b] = entry;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        reserved
            .get(block)
            .and_then(|grid| grid.get(point).copied())
            .unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Fact extractors (plain walks over the MIR — naive, allocation-happy).
// ---------------------------------------------------------------------------

fn stmt_assign_dest_local(stmt: &glyim_mir::Statement) -> Option<usize> {
    match &stmt.kind {
        StatementKind::Assign(place, _) => Some(place.local.to_raw() as usize),
        _ => None,
    }
}

/// Every place read by a statement (`Ref` reads its borrowed place).
fn statement_reads(kind: &StatementKind) -> Vec<Place> {
    match kind {
        StatementKind::Assign(_, rvalue) => rvalue_reads(rvalue),
        _ => Vec::new(),
    }
}

/// Every place read by an rvalue (production `walk_rvalue_reads` rules).
fn rvalue_reads(rvalue: &Rvalue) -> Vec<Place> {
    match rvalue {
        Rvalue::Use(operand) => operand_reads(operand),
        Rvalue::Ref(place, _) => vec![place.clone()],
        Rvalue::BinaryOp(_, ops) => [operand_reads(&ops[0]), operand_reads(&ops[1])].concat(),
        Rvalue::UnaryOp(_, operand) => operand_reads(operand),
        Rvalue::Aggregate(_, operands) => operands.iter().flat_map(operand_reads).collect(),
        Rvalue::Discriminant(place) | Rvalue::Len(place) => vec![place.clone()],
        Rvalue::Cast(_, operand, _) => operand_reads(operand),
        Rvalue::Repeat(operand, _) => operand_reads(operand),
    }
}

fn operand_reads(operand: &Operand) -> Vec<Place> {
    match operand {
        Operand::Copy(place) | Operand::Move(place) => vec![place.clone()],
        Operand::Constant(_) => Vec::new(),
    }
}

/// Every place read by a terminator (`Drop` is a move-out, not a read).
fn terminator_reads(kind: &TerminatorKind) -> Vec<Place> {
    match kind {
        TerminatorKind::Goto { .. } | TerminatorKind::Return | TerminatorKind::Unreachable => {
            Vec::new()
        }
        TerminatorKind::SwitchInt { discr, .. } => operand_reads(discr),
        TerminatorKind::Call { func, args, .. } => {
            let mut reads = operand_reads(func);
            for arg in args {
                reads.extend(operand_reads(arg));
            }
            reads
        }
        TerminatorKind::Assert { cond, .. } => operand_reads(cond),
        TerminatorKind::Drop { .. } => Vec::new(),
    }
}

/// Every place written by a terminator (`Call` destination, `Drop` place).
fn terminator_writes(kind: &TerminatorKind) -> Vec<Place> {
    match kind {
        TerminatorKind::Call { destination, .. } => vec![destination.clone()],
        TerminatorKind::Drop { place, .. } => vec![place.clone()],
        _ => Vec::new(),
    }
}

fn successors(block: usize, body: &Body) -> Vec<usize> {
    let kind = &body.basic_blocks[BasicBlockIdx::from_usize(block)]
        .terminator
        .kind;
    match kind {
        TerminatorKind::Goto { target } => vec![target.to_raw() as usize],
        TerminatorKind::SwitchInt { targets, .. } => {
            let mut succs: Vec<usize> =
                targets.iter().map(|(_, bb)| bb.to_raw() as usize).collect();
            succs.push(targets.otherwise().to_raw() as usize);
            succs
        }
        TerminatorKind::Return | TerminatorKind::Unreachable => Vec::new(),
        TerminatorKind::Call { target, .. } => {
            let mut succs = Vec::new();
            if let Some(t) = target {
                succs.push(t.to_raw() as usize);
            }
            succs
        }
        TerminatorKind::Assert { target, .. } => {
            let succs = vec![target.to_raw() as usize];
            succs
        }
        TerminatorKind::Drop { target, .. } => {
            let succs = vec![target.to_raw() as usize];
            succs
        }
    }
}

fn predecessors(block: usize, body: &Body) -> Vec<usize> {
    let mut preds = Vec::new();
    for (block_idx, _) in body.basic_blocks.iter_enumerated() {
        if successors(block_idx.to_raw() as usize, body).contains(&block) {
            preds.push(block_idx.to_raw() as usize);
        }
    }
    preds
}

// ---------------------------------------------------------------------------
// Rule tables (naive restatements of production's decision functions).
// ---------------------------------------------------------------------------

/// Does a new borrow of `new_kind` conflict with the active loan of
/// `active_kind`? (Production `conflicts_with_active`.)
fn conflicts_with_active(
    active_kind: &BorrowKind,
    new_kind: &BorrowKind,
    reservation: bool,
) -> bool {
    match (active_kind, new_kind) {
        (BorrowKind::Shared, BorrowKind::Shared) => false,
        (BorrowKind::Mut { .. }, BorrowKind::Shared) if reservation => false,
        (BorrowKind::Mut { .. }, _) | (_, BorrowKind::Mut { .. }) => true,
        (BorrowKind::Unique, _) | (_, BorrowKind::Unique) => true,
    }
}

/// Do two places overlap? Same local first, then the shared projection
/// prefix: equal field/variant chains continue, provably disjoint
/// projections stop, everything else conservatively overlaps.
fn places_overlap(a: &Place, b: &Place) -> bool {
    if a.local != b.local {
        return false;
    }
    let min_len = a.projection.len().min(b.projection.len());
    for i in 0..min_len {
        if !projections_overlap(&a.projection[i], &b.projection[i]) {
            return false;
        }
    }
    // One projection is a prefix of the other — they overlap.
    true
}

/// The pairwise projection verdict (production `places_conflict` arm
/// table, restated per pair).
fn projections_overlap(a: &ProjectionElem, b: &ProjectionElem) -> bool {
    use ProjectionElem as P;
    match (a, b) {
        (P::Deref, P::Deref) => true,
        (P::Field(f1), P::Field(f2)) => f1 == f2,
        (P::Downcast(v1), P::Downcast(v2)) => v1 == v2,
        (P::Index(_), P::Index(_)) => true, // may alias
        (
            P::ConstantIndex {
                offset: o1,
                from_end: false,
                ..
            },
            P::ConstantIndex {
                offset: o2,
                from_end: false,
                ..
            },
        ) => o1 == o2,
        (P::ConstantIndex { from_end: true, .. }, P::ConstantIndex { from_end: true, .. }) => true,
        (P::ConstantIndex { .. }, P::ConstantIndex { .. }) => true,
        (P::Field(_), P::Index(_)) | (P::Index(_), P::Field(_)) => false,
        (
            P::Subslice {
                from: f1,
                to: t1,
                from_end: false,
            },
            P::Subslice {
                from: f2,
                to: t2,
                from_end: false,
            },
        ) => f1 < t2 && f2 < t1,
        (
            P::Subslice {
                from,
                to,
                from_end: false,
            },
            P::ConstantIndex {
                offset,
                from_end: false,
                ..
            },
        )
        | (
            P::ConstantIndex {
                offset,
                from_end: false,
                ..
            },
            P::Subslice {
                from,
                to,
                from_end: false,
            },
        ) => offset >= from && offset < to,
        _ => true, // mixed/unknown at the same depth: conservatively overlap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_core::arena::IndexVec;
    use glyim_core::def_id::{CrateId, DefId, LocalDefId};
    use glyim_mir::VariantIdx;
    use glyim_mir::{
        BasicBlockData, BasicBlockIdx, LocalIdx, SourceInfo, Terminator, TerminatorKind,
    };
    use glyim_span::Span;
    use glyim_type::FieldIdx;

    fn place_with(local: usize, projs: &[ProjectionElem]) -> Place {
        Place {
            local: LocalIdx::from_usize(local),
            projection: projs.to_vec().into_boxed_slice(),
        }
    }

    fn ci(offset: u64, from_end: bool) -> ProjectionElem {
        ProjectionElem::ConstantIndex {
            offset,
            min_length: 0,
            from_end,
        }
    }

    fn sub(from: u64, to: u64, from_end: bool) -> ProjectionElem {
        ProjectionElem::Subslice { from, to, from_end }
    }

    #[test]
    fn projections_overlap_table_is_exact() {
        use ProjectionElem as P;
        let f0 = P::Field(FieldIdx::from_usize(0));
        let f1 = P::Field(FieldIdx::from_usize(1));
        let idx = P::Index(LocalIdx::from_usize(0));
        let idx2 = P::Index(LocalIdx::from_usize(1));

        assert!(projections_overlap(&P::Deref, &P::Deref));
        assert!(projections_overlap(&f0, &f0));
        assert!(!projections_overlap(&f0, &f1));
        assert!(projections_overlap(
            &P::Downcast(VariantIdx::from_usize(0)),
            &P::Downcast(VariantIdx::from_usize(0))
        ));
        assert!(!projections_overlap(
            &P::Downcast(VariantIdx::from_usize(0)),
            &P::Downcast(VariantIdx::from_usize(1))
        ));
        assert!(projections_overlap(&idx, &idx2));
        assert!(projections_overlap(&ci(1, false), &ci(1, false)));
        assert!(!projections_overlap(&ci(1, false), &ci(2, false)));
        assert!(projections_overlap(&ci(1, true), &ci(2, true)));
        assert!(projections_overlap(&ci(1, true), &ci(2, false)));
        assert!(!projections_overlap(&f0, &idx));
        assert!(!projections_overlap(&idx, &f0));
        assert!(projections_overlap(&P::Deref, &f0));
    }

    #[test]
    fn subslice_overlap_boundaries() {
        assert!(projections_overlap(&sub(0, 3, false), &sub(2, 5, false)));
        assert!(!projections_overlap(&sub(0, 2, false), &sub(2, 4, false)));
        assert!(!projections_overlap(&sub(2, 4, false), &sub(0, 2, false)));
    }

    #[test]
    fn subslice_vs_constant_index_boundaries() {
        let s = sub(2, 4, false);
        assert!(projections_overlap(&s, &ci(2, false)));
        assert!(!projections_overlap(&s, &ci(4, false)));
        assert!(!projections_overlap(&s, &ci(1, false)));
        assert!(!projections_overlap(&s, &ci(5, false)));
        assert!(projections_overlap(&ci(3, false), &s));
    }

    #[test]
    fn places_overlap_prefix_and_local_rules() {
        let root_a = place_with(0, &[]);
        let root_b = place_with(1, &[]);
        let field0 = place_with(0, &[ProjectionElem::Field(FieldIdx::from_usize(0))]);
        let field1 = place_with(0, &[ProjectionElem::Field(FieldIdx::from_usize(1))]);
        assert!(!places_overlap(&root_a, &root_b));
        assert!(places_overlap(&root_a, &field0));
        assert!(places_overlap(&field0, &root_a));
        assert!(!places_overlap(&field0, &field1));
    }

    #[test]
    fn accesses_through_loan_only_counts_the_deref_of_the_loan_local() {
        let loan = LoanFact {
            dest: 3,
            borrowed_place: place_with(1, &[]),
            kind: BorrowKind::Shared,
            two_phase: false,
            created_block: 0,
            created_stmt: 0,
        };
        let deref = place_with(3, &[ProjectionElem::Deref]);
        let deref_field = place_with(
            3,
            &[
                ProjectionElem::Deref,
                ProjectionElem::Field(FieldIdx::from_usize(0)),
            ],
        );
        let plain = place_with(3, &[]);
        let other = place_with(2, &[ProjectionElem::Deref]);
        assert!(accesses_through_loan(&deref, &loan));
        assert!(accesses_through_loan(&deref_field, &loan));
        assert!(!accesses_through_loan(&plain, &loan));
        assert!(!accesses_through_loan(&other, &loan));
    }

    #[test]
    fn terminator_writes_cover_call_destination_and_drop_place() {
        let dest = place_with(1, &[]);
        let dropped = place_with(2, &[]);
        let call = TerminatorKind::Call {
            func: Operand::Copy(place_with(0, &[])),
            args: vec![],
            destination: dest.clone(),
            target: Some(BasicBlockIdx::from_usize(1)),
        };
        assert_eq!(terminator_writes(&call), vec![dest]);
        let drop = TerminatorKind::Drop {
            place: dropped.clone(),
            target: BasicBlockIdx::from_usize(1),
        };
        assert_eq!(terminator_writes(&drop), vec![dropped]);
        assert!(terminator_writes(&TerminatorKind::Return).is_empty());
    }

    fn terminator(kind: TerminatorKind) -> Terminator {
        Terminator {
            kind,
            source_info: SourceInfo::new(Span::DUMMY),
        }
    }

    fn body_with(terminators: Vec<Terminator>) -> Body {
        let def_id = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
        let mut body = Body::dummy(def_id);
        let blocks: Vec<BasicBlockData> = terminators
            .into_iter()
            .map(|t| {
                let mut b = BasicBlockData::new(t);
                b.statements = Vec::new();
                b
            })
            .collect();
        body.basic_blocks = IndexVec::from_vec(blocks);
        body
    }

    #[test]
    fn predecessors_and_successors_follow_the_cfg() {
        let body = body_with(vec![
            terminator(TerminatorKind::Goto {
                target: BasicBlockIdx::from_usize(1),
            }),
            terminator(TerminatorKind::Goto {
                target: BasicBlockIdx::from_usize(2),
            }),
            terminator(TerminatorKind::Return),
        ]);
        assert_eq!(successors(0, &body), vec![1]);
        assert_eq!(successors(1, &body), vec![2]);
        assert!(successors(2, &body).is_empty());
        assert!(predecessors(0, &body).is_empty());
        assert_eq!(predecessors(1, &body), vec![0]);
        assert_eq!(predecessors(2, &body), vec![1]);
    }
}
