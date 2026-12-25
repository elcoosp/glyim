//! Structured-fuzzing consumer walkthrough (plan M4.6).
//!
//! The three structured faces M4.6 adds on top of the raw-byte targets,
//! driven deterministically from recorded seeds (no libFuzzer needed):
//!
//! 1. **Token-level parsing** — a token soup assembled from the grammar's
//!    own token pool, parsed with the lossless round-trip invariant.
//! 2. **Random valid MIR through the pipeline** — seeded multi-block
//!    bodies through the optimizer (validator after every pass) and the
//!    reference interpreter, via
//!    [`glyim_test::property::mir_passes::drive_body_through_passes`].
//! 3. **Smith + mutation compile** — a seeded, valid-by-construction
//!    program, deterministically mutated at the line level, compiled to
//!    MIR.
//!
//! Every face reports the seed it used, so any finding the fuzz targets
//! surface is reproducible from one number. Run with:
//!
//! ```text
//! cargo run -p glyim-test --example structured_fuzzing_walkthrough
//! ```

use glyim_core::CrateId;
use glyim_core::def_id::{DefId, LocalDefId};
use glyim_db::CrateConfig;
use glyim_smith::GeneratorProfile;
use glyim_test::property::mir::MirBodyGenerator;
use glyim_test::property::mir_passes::drive_body_through_passes;
use glyim_type::Ty;

/// A tiny deterministic token soup: the same selection scheme the
/// `fuzz_parse_tokens` target uses, fed from a fixed byte sequence.
fn token_soup() -> String {
    const TOKENS: &[&str] = &[
        "fn", "main", "(", ")", "{", "let", "x", "=", "1", ";", "match",
    ];
    [0x03u8, 0x21, 0x05, 0x27, 0x0a]
        .iter()
        .map(|b| TOKENS[usize::from(*b) % TOKENS.len()])
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Token-level parse face: no panic, lossless round-trip.
    let soup = token_soup();
    let parsed = glyim_frontend::parse_to_syntax(&soup, glyim_span::FileId::from_usize(0));
    assert_eq!(parsed.root.to_string(), soup, "round-trip must be lossless");
    println!("1. token soup parsed losslessly: {soup:?}");

    // 2. Random valid MIR face: five seeded bodies through the pass
    //    pipeline and the interpreter.
    println!("2. random valid MIR through optimize + interpreter:");
    let ctx = glyim_test::test_ty_ctx().freeze();
    for seed in [11u64, 23, 42, 97, 128] {
        let body = {
            let mut generator = MirBodyGenerator::new(seed);
            generator.generate_multi_block_body(
                DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(1)),
                Ty::I32,
            )
        };
        let outcome = drive_body_through_passes(&ctx, body)
            .map_err(|e| format!("seed {seed}: pipeline rejected generated MIR: {e}"))?;
        println!(
            "   seed {seed:>4}: {} stmts -> {} stmts, {} blocks, interp {}",
            outcome.statements_before,
            outcome.statements_after,
            outcome.blocks_after,
            match &outcome.interp {
                Ok(()) => "ran to exit".to_owned(),
                Err(e) => format!("guest error recorded: {e}"),
            }
        );
    }

    // 3. Smith + mutation face: a seeded valid program, deterministically
    //    mutated, compiled to MIR (the pipeline returns diagnostics for
    //    mutated, type-broken programs — a panic would be the bug).
    let program = glyim_smith::generate(GeneratorProfile::Scalars, 1234, 6)
        .map_err(|e| format!("smith profile/seed/size are in range: {e}"))?;
    println!(
        "3. smith program (profile {:?}, seed {}, size {}): {} lines",
        program.profile,
        program.seed,
        program.size,
        program.source.lines().count()
    );
    let mutated = format!(
        "{}{}",
        program.source, "\nfn extra_mutated_fn() -> i32 { 1 }"
    );
    let scratch = std::env::temp_dir().join("glyim-walkthrough-smith-mutated.g");
    std::fs::write(&scratch, mutated)?;
    let config = CrateConfig {
        name: "walkthrough".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    };
    let mut db = glyim_db::Database::new(config);
    let compiled = glyim_pipeline::compile_file_to_mir(&mut db, &scratch, 0);
    match compiled {
        Ok(mir) => println!(
            "   mutated program compiled: {} MIR bodies",
            mir.bodies.len()
        ),
        Err(diags) => println!(
            "   mutated program diagnosed ({} diagnostic(s)) — Result face, no panic",
            diags.len()
        ),
    }
    Ok(())
}
