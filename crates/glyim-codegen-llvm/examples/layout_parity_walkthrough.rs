//! Layout-parity oracle consumer walkthrough (plan M4.9, CO-9a).
//!
//! Prints every corpus type's two layout faces side by side — the
//! canonical `glyim-layout` `Size`/`Align` and the production LLVM
//! lowering measured with LLVM's own `TargetData` — then asserts the
//! plan-M4.9 `DoD` ("layout disagreements = 0"). This is the runnable
//! proof that the backend's emitted types agree with the ABI the
//! interpreter and the bytecode backend share.
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-codegen-llvm --example layout_parity_walkthrough
//! ```

use glyim_codegen_llvm::layout_oracle::{measure_corpus, parity_corpus};
use glyim_core::primitives::TargetInfo;
use glyim_test::with_fresh_ty_ctx;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let target = TargetInfo::x86_64();
    let (ctx, corpus) = with_fresh_ty_ctx(parity_corpus);
    let measurements = measure_corpus(&ctx, &target, &corpus)?;

    println!(
        "CO-9a layout parity over {} corpus types (target {})",
        corpus.len(),
        target.triple
    );
    println!("{:<24} {:>9} {:>9}   verdict", "type", "glyim", "llvm-td");
    println!("{}", "-".repeat(60));
    for m in &measurements {
        let face = |r: &Result<(u64, u64), String>| match r {
            Ok((size, align)) => format!("{size:>3}/{align:<5}"),
            Err(_) => "reject".to_owned(),
        };
        let verdict = if m.disagreements().is_empty() {
            "ok"
        } else {
            "DISAGREE"
        };
        println!(
            "{:<24} {:>9} {:>9}   {verdict}",
            m.label,
            face(&m.glyim),
            face(&m.llvm)
        );
    }
    println!("{}", "-".repeat(60));
    let disagreements: Vec<_> = measurements
        .iter()
        .flat_map(glyim_codegen_llvm::layout_oracle::Measurement::disagreements)
        .collect();
    if disagreements.is_empty() {
        println!("layout disagreements = 0 — plan M4.9 DoD satisfied");
    } else {
        for d in &disagreements {
            println!("{d:?}");
        }
        std::process::exit(1);
    }
    Ok(())
}
