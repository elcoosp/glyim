//! Stdlib compile-cost bench (RG-21: "stdlib benchmark suite has budgets").
//!
//! The assembler runs on every `--with-stdlib` compile — it emits the
//! stdlib modules that the compiler then lexes and parses — so its cost is
//! part of every user build's critical path. This bench pins the cost of
//! assembling the full stdlib and of lexing/parsing the assembled source
//! (the two phases the prepend pays). Dependency-free (`harness = false`),
//! mirroring the other watch benches; the committed budgets live in
//! `perf/stdlib-bench.json`.
//!
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-lang-std --bench stdlib
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_frontend::{lex, parse_to_syntax};
use glyim_lang_std::{std_modules, std_source, std_source_assembled};
use glyim_span::FileId;

/// Samples averaged per measurement.
const ITERATIONS: usize = 20;

fn mean_ns(mut body: impl FnMut()) -> u128 {
    // One warmup pass so the first-touch page faults do not skew the mean.
    body();
    let start = Instant::now();
    for _ in 0..ITERATIONS {
        body();
    }
    start.elapsed().as_nanos() / ITERATIONS as u128
}

fn main() {
    let assembled = std_source_assembled();
    assert!(!assembled.is_empty(), "assembled stdlib must not be empty");

    let assemble = mean_ns(|| {
        black_box(std_source_assembled());
    });

    let lex_assembled = mean_ns(|| {
        let result = lex(&assembled, FileId::from_usize(0));
        black_box(result.tokens.len());
    });

    let parse_assembled = mean_ns(|| {
        let result = parse_to_syntax(&assembled, FileId::from_usize(0));
        black_box(result.diagnostics.len());
    });

    let parse_modules = mean_ns(|| {
        let mut diagnostics = 0usize;
        for name in std_modules() {
            let source = std_source(name).unwrap_or("");
            let result = parse_to_syntax(source, FileId::from_usize(0));
            diagnostics += result.diagnostics.len();
        }
        black_box(diagnostics);
    });

    println!("stdlib bench (mean over {ITERATIONS} iterations):");
    println!("assemble mean_ns={assemble}");
    println!("lex_assembled mean_ns={lex_assembled}");
    println!("parse_assembled mean_ns={parse_assembled}");
    println!("parse_modules mean_ns={parse_modules}");
}
