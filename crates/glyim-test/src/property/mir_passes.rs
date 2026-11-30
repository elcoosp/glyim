//! Random *valid* MIR driven through the optimizer and the reference
//! interpreter (plan M4.6 — "random valid MIR through the builder (feeding
//! passes, validator, LLVM lowering, interpreter)").
//!
//! The generator side lives in [`super::mir::MirBodyGenerator::
//! generate_multi_block_body`]; this module is the driver the property
//! tests and the `fuzz_mir_passes` target share. The contract under test:
//! a body that is valid by construction must
//!
//! 1. pass [`glyim_opt::optimize`] (which runs the M5.5 validator after
//!    every pass — an `OptError` here names the pass that broke it), and
//! 2. execute on the reference interpreter without a host panic (guest
//!    level failures are ordinary `InterpResult::Err` values, recorded —
//!    never unwrapped).
//!
//! A host panic anywhere in this chain is the ICE class M4.6 exists to
//! find; the fuzz target and the property test below make the chain run
//! continuously instead of only over hand-written fixtures.

use std::sync::Arc;

use glyim_mir::Body;
use glyim_mir_interp::Interpreter;
use glyim_type::TyCtx;

/// What one drive-through produced. Statement counts bracket the optimizer
/// (before vs after), the interpreter outcome is recorded as `Ok` (exit
/// path reached) or the guest-level error text — a host panic aborts the
/// process and is the bug, not an outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassOutcome {
    /// Statement count fed into the optimizer.
    pub statements_before: usize,
    /// Statement count the optimizer left (passes may eliminate some).
    pub statements_after: usize,
    /// Block count after optimization (CFG simplification may merge).
    pub blocks_after: usize,
    /// The interpreter outcome: `Ok(())` when the body ran to its exit,
    /// or the guest-level error text (recorded, not a panic).
    pub interp: Result<(), String>,
}

/// Drive one generated body through validate → optimize → validate →
/// interpreter. `Err` means an *invariant of the generator contract* was
/// broken (the optimizer rejected valid-by-construction MIR, or a pass
/// violated it) — exactly what the property test and the fuzz target
/// surface.
///
/// # Panics
/// Never on its own: the interpreter is run with a bounded step limit and
/// its failures are recorded. A panic inside the optimizer or interpreter
/// is the ICE the property/fuzz pair exists to catch, and propagates to
/// the harness by design.
pub fn drive_body_through_passes(ctx: &TyCtx, body: Body) -> Result<PassOutcome, String> {
    let statements_before: usize = body.basic_blocks.iter().map(|b| b.statements.len()).sum();
    let optimized = glyim_opt::optimize(ctx, Arc::new(body.clone()))
        .map_err(|e| format!("optimizer rejected generated body: {e}"))?;
    let statements_after: usize = optimized
        .body
        .basic_blocks
        .iter()
        .map(|b| b.statements.len())
        .sum();
    let blocks_after = optimized.body.basic_blocks.len();

    // The interpreter is the semantic oracle (C5): the optimized body must
    // still execute. Guest-level failures (e.g. overflow semantics) are
    // recorded, not unwrapped — the property under test is "no host panic,
    // no optimizer-introduced invalidity", not a pinned exit value.
    let interp = {
        let mut interpreter = Interpreter::new(ctx).with_step_limit(100_000);
        match interpreter.run_body(&optimized.body) {
            Ok(()) => Ok(()),
            Err(e) => Err(format!("{e}")),
        }
    };

    Ok(PassOutcome {
        statements_before,
        statements_after,
        blocks_after,
        interp,
    })
}
