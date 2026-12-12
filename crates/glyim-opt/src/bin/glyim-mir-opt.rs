//! `glyim-mir-opt` — run chosen MIR passes on a `.gmir` file (plan §6 M5.7 / CO-2).
//!
//! The plan names this tool verbatim: *"`glyim-mir-opt` runs chosen
//! passes on a `.gmir` file"* for data-driven pass testing. Parse the
//! input (fresh type arena; `.gmir` v1 bodies are self-contained), run
//! the requested builtin passes through the M5.11 pass manager
//! (validator after every pass), and render the result — or the pass
//! manager's typed error — back out. Dependency-light on purpose: the
//! flag surface is four options, hand-rolled.
//!
//! ```text
//! glyim-mir-opt --passes dce,constant_prop in.gmir
//! glyim-mir-opt --list-passes
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use glyim_core::Interner;
use glyim_mir::text::{parse_body, render_body};
use glyim_opt::{BuiltinMirPass, MirPass as _, PassPlan, optimize_with_plan};
use glyim_type::TyCtxMut;

struct Args {
    passes: String,
    out: Option<PathBuf>,
    list_passes: bool,
    input: Option<PathBuf>,
}

fn parse_args() -> Args {
    let mut args = Args {
        passes: "all".to_string(),
        out: None,
        list_passes: false,
        input: None,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--passes" => {
                args.passes = iter.next().unwrap_or_else(|| {
                    eprintln!("--passes needs a comma-separated list");
                    std::process::exit(2);
                });
            }
            "--out" => {
                args.out = Some(PathBuf::from(iter.next().unwrap_or_else(|| {
                    eprintln!("--out needs a path");
                    std::process::exit(2);
                })));
            }
            "--list-passes" => args.list_passes = true,
            other => {
                if other.starts_with("--") {
                    eprintln!("unknown flag `{other}`");
                    std::process::exit(2);
                }
                args.input = Some(PathBuf::from(other));
            }
        }
    }
    args
}

fn main() {
    let args = parse_args();
    if args.list_passes {
        for pass in BuiltinMirPass::ALL {
            println!("{}", pass.id());
        }
        return;
    }
    let input = args.input.clone().unwrap_or_else(|| {
        eprintln!("usage: glyim-mir-opt [--passes LIST] [--out FILE] <input.gmir>");
        std::process::exit(2);
    });

    let plan = if args.passes == "all" {
        PassPlan::from_passes(BuiltinMirPass::ALL)
    } else {
        let ids: Vec<BuiltinMirPass> = args
            .passes
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| {
                BuiltinMirPass::from_id(id)
                    .unwrap_or_else(|| panic!("unknown pass id `{id}` (see --list-passes)"))
            })
            .collect();
        PassPlan::from_passes(&ids)
    }
    .unwrap_or_else(|| panic!("empty pass plan"));

    let source = std::fs::read_to_string(&input)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", input.display()));
    let mut ctx = TyCtxMut::new(Interner::default());
    let body = parse_body(&source, &mut ctx).unwrap_or_else(|e| panic!("{e}"));
    let frozen = ctx.freeze();
    let outcome = optimize_with_plan(&frozen, Arc::new(body), &plan);
    let text = match outcome {
        Ok(optimized) => render_body(&optimized.body, &ctx).unwrap_or_else(|e| panic!("{e}")),
        Err(err) => format!("; optimization failed: {err}\n"),
    };
    match &args.out {
        Some(path) => {
            std::fs::write(path, &text)
                .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
            println!("wrote {}", path.display());
        }
        None => print!("{text}"),
    }
}
