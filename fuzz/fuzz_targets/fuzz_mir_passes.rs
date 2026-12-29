#![no_main]
// Target 4 (plan M4.6 — "random valid MIR through the builder (feeding
// passes, validator, … interpreter)"). The fuzzer's bytes choose a seed;
// the seeded generator produces a multi-block body that is valid by
// construction, and the shared M4.6 driver runs it through the optimizer
// (which validates after every pass) and the reference interpreter.
//
// Invariants checked per input:
//   1. nothing in the chain may panic (libFuzzer catches any panic),
//   2. the optimizer must accept every generated body — a rejection is a
//      generator-contract bug and is panicked with the seed so the
//      reproducer is one number,
//   3. guest-level interpreter failures are recorded, never unwrapped.

use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;

static PANIC_HOOK: OnceLock<()> = OnceLock::new();

fn install_hook() {
    PANIC_HOOK.get_or_init(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            eprintln!("PANIC — see /tmp/glyim-fuzz-last-seed.txt");
            default_hook(info);
        }));
    });
}

fuzz_target!(|data: &[u8]| {
    install_hook();
    if data.len() < 2 {
        return;
    }
    // Bytes 0..8: the seed; byte 8: a size knob (kept tiny — the goal is
    // pass-pipeline coverage, not big programs).
    let mut seed = 0u64;
    for (i, b) in data.iter().take(8).enumerate() {
        seed |= u64::from(*b) << (i * 8);
    }
    let ctx = glyim_test::test_ty_ctx().freeze();
    let body = {
        let mut generator = glyim_test::property::mir::MirBodyGenerator::new(seed);
        generator.generate_multi_block_body(
            glyim_core::def_id::DefId::new(
                glyim_core::CrateId::from_usize(0),
                glyim_core::def_id::LocalDefId::from_usize(1),
            ),
            glyim_type::Ty::I32,
        )
    };
    let _ = std::fs::write("/tmp/glyim-fuzz-last-seed.txt", seed.to_string());
    let outcome = glyim_test::property::mir_passes::drive_body_through_passes(&ctx, body);
    match outcome {
        Ok(passed) => {
            // Guest-level failures are legal outcomes (recorded); host
            // panics never reach this line.
            let _ = passed;
        }
        Err(reason) => {
            // The generator promises valid-by-construction MIR; the
            // optimizer rejecting one is exactly the bug this target
            // exists to catch. Panic with the seed so the corpus entry
            // reproduces from one number.
            std::panic::panic_any(format!(
                "seed {seed}: generated MIR rejected by the pass pipeline: {reason}"
            ));
        }
    }
});
