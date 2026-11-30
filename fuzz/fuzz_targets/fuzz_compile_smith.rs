#![no_main]
// Target 5 (plan M4.6 — "mutation-based typeck"): a smith-seeded compile
// fuzzer. The bytes choose a generator profile, seed and size; the seeded
// smith program (valid Glyim by construction) is then *mutated* at the
// line level (delete / duplicate / shuffle a bounded number of lines) so
// the compile pipeline sees type-preserving *and* type-breaking inputs
// that are far closer to real programs than raw byte noise. Invariant:
// compile_file_to_mir must return Result — never panic.

use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;

static PANIC_HOOK: OnceLock<()> = OnceLock::new();

fn install_hook() {
    PANIC_HOOK.get_or_init(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            eprintln!("PANIC — see /tmp/glyim-fuzz-smith-mutated.g");
            default_hook(info);
        }));
    });
}

fn mutate(lines: &[&str], byte: u8, seed: u64) -> String {
    // Deterministic per (input, seed): the mutation plan is derived from
    // the fuzzer bytes plus the seed so corpus entries reproduce.
    let mut rng = seed;
    let mut pick = move |mask: u64, mod_: u64| -> u64 {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        (rng ^ mask) % mod_.max(1)
    };
    let mut out: Vec<&str> = Vec::with_capacity(lines.len() + 2);
    for (i, line) in lines.iter().enumerate() {
        match pick(u64::from(byte), 8) {
            // Delete a line (type-breaking mutation).
            0 if i > 0 => {}
            // Duplicate a line.
            1 => {
                out.push(line);
                out.push(line);
            }
            // Shuffle two adjacent lines.
            2 if i + 1 < lines.len() => {
                out.push(lines[i + 1]);
                out.push(line);
            }
            _ => out.push(line),
        }
    }
    out.join("\n")
}

fuzz_target!(|data: &[u8]| {
    install_hook();
    if data.len() < 10 {
        return;
    }
    let profiles = [
        glyim_smith::GeneratorProfile::Scalars,
        glyim_smith::GeneratorProfile::ControlFlow,
        glyim_smith::GeneratorProfile::StructsEnumsMatch,
        glyim_smith::GeneratorProfile::Functions,
        glyim_smith::GeneratorProfile::Generics,
    ];
    let profile = profiles[data[0] as usize % profiles.len()];
    let mut seed = 0u64;
    for (i, b) in data.iter().skip(1).take(8).enumerate() {
        seed |= u64::from(*b) << (i * 8);
    }
    let size = usize::from(data[9] % 12) + 4;
    let Ok(program) = glyim_smith::generate(profile, seed, size) else {
        return;
    };
    let lines: Vec<&str> = program.source.lines().collect();
    let mutated = mutate(&lines, data[9], seed);
    let _ = std::fs::write("/tmp/glyim-fuzz-smith-mutated.g", &mutated);

    let scratch = std::env::temp_dir().join("glyim-fuzz-smith-input.g");
    if std::fs::write(&scratch, &mutated).is_err() {
        return;
    }
    let config = glyim_db::CrateConfig {
        name: "fuzz_smith".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    };
    let mut db = glyim_db::Database::new(config);
    // The contract: Result<_, Vec<GlyimDiagnostic>>. A panic inside the
    // pipeline is the bug libFuzzer reports. Do not unwrap the result.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = glyim_pipeline::compile_file_to_mir(&mut db, &scratch, 0);
    }));
});
