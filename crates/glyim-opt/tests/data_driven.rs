//! Data-driven MIR pass tests — plan §6 M5.7 / §5.3 CO-2 (LLVM `opt` +
//! `FileCheck` style).
//!
//! Plan acceptance line (M5.7): *"Textual MIR `.gmir` + `glyim-mir-opt` +
//! FileCheck-style tests; migrate pass unit tests to data-driven fixtures
//! (CO-2)"*. Each `tests/fixtures/*.gmir` file is a self-contained pass
//! test: the body parses through the `.gmir` textual face, a `; passes:`
//! directive names the builtin passes to run (through the M5.11 pass
//! manager, validator after every pass), and `; CHECK:` /
//! `; CHECK-NOT:` comment lines assert substrings of the rendered
//! output — `CHECK` lines must match in order, `CHECK-NOT` lines must
//! match nowhere. The rendered output IS the `glyim-mir-opt` CLI's
//! stdout, so these fixtures double as its behavior spec.

use std::sync::Arc;

use glyim_core::Interner;
use glyim_mir::Body;
use glyim_mir::text::{parse_body, render_body};
use glyim_opt::{BuiltinMirPass, PassPlan, optimize_with_plan};
use glyim_type::TyCtxMut;

/// One parsed fixture: body, pass plan, CHECK expectations.
struct Fixture {
    name: &'static str,
    source: &'static str,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "dce_dead_store",
        source: include_str!("fixtures/dce_dead_store.gmir"),
    },
    Fixture {
        name: "const_prop_folds",
        source: include_str!("fixtures/const_prop_folds.gmir"),
    },
    Fixture {
        name: "unreachable_elim",
        source: include_str!("fixtures/unreachable_elim.gmir"),
    },
    Fixture {
        name: "cfg_simplify_edge",
        source: include_str!("fixtures/cfg_simplify_edge.gmir"),
    },
];

/// The `; CHECK:` / `; CHECK-NOT:` expectations of one fixture.
#[derive(Debug)]
enum Check {
    /// Must appear, and after the previous `Check::InOrder` match.
    InOrder(String),
    /// Must appear nowhere.
    Not(String),
}

fn parse_checks(source: &str) -> (Option<Vec<BuiltinMirPass>>, Vec<Check>) {
    let mut passes: Option<Vec<BuiltinMirPass>> = None;
    let mut checks = Vec::new();
    for line in source.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("; passes:") {
            let ids: Vec<BuiltinMirPass> = rest
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| {
                    BuiltinMirPass::from_id(id)
                        .unwrap_or_else(|| panic!("fixture names unknown pass `{id}`"))
                })
                .collect();
            passes = Some(ids);
        } else if let Some(rest) = line.strip_prefix("; CHECK-NOT:") {
            checks.push(Check::Not(rest.trim().to_string()));
        } else if let Some(rest) = line.strip_prefix("; CHECK:") {
            checks.push(Check::InOrder(rest.trim().to_string()));
        }
    }
    (passes, checks)
}

/// Run one fixture end to end: strip checks, parse, optimize, render,
/// verify the expectations.
fn run_fixture(fixture: &Fixture) {
    let (passes, checks) = parse_checks(fixture.source);
    let body_source: String = fixture
        .source
        .lines()
        .filter(|l| !l.trim_start().starts_with(';'))
        .collect::<Vec<_>>()
        .join("\n");

    let mut ctx = TyCtxMut::new(Interner::default());
    let body: Body = parse_body(&body_source, &mut ctx)
        .unwrap_or_else(|e| panic!("{}: fixture body must parse: {e}", fixture.name));
    let plan_ids = passes.unwrap_or_else(|| panic!("{}: missing `; passes:`", fixture.name));
    let plan = PassPlan::from_passes(&plan_ids)
        .unwrap_or_else(|| panic!("{}: empty pass plan", fixture.name));

    let frozen = ctx.freeze();
    let optimized = optimize_with_plan(&frozen, Arc::new(body), &plan)
        .unwrap_or_else(|e| panic!("{}: optimization failed: {e}", fixture.name));
    let output = render_body(&optimized.body, &ctx)
        .unwrap_or_else(|e| panic!("{}: render failed: {e}", fixture.name));

    // FileCheck semantics: CHECK lines match in order; CHECK-NOT anywhere.
    let mut cursor = 0usize;
    for check in &checks {
        match check {
            Check::InOrder(needle) => {
                let found = output[cursor.min(output.len())..]
                    .find(needle.as_str())
                    .map(|at| cursor + at);
                assert!(
                    found.is_some(),
                    "{}: CHECK `{needle}` not found (in order) in:\n{output}",
                    fixture.name
                );
                cursor = found.expect("checked above");
            }
            Check::Not(needle) => {
                assert!(
                    !output.contains(needle.as_str()),
                    "{}: CHECK-NOT `{needle}` matched in:\n{output}",
                    fixture.name
                );
            }
        }
    }
}

#[test]
fn data_driven_pass_fixtures() {
    for fixture in FIXTURES {
        run_fixture(fixture);
    }
}

/// Every fixture's `; passes:` directives name real builtin pass ids.
#[test]
fn fixture_pass_directives_resolve() {
    for fixture in FIXTURES {
        let (passes, _) = parse_checks(fixture.source);
        assert!(passes.is_some(), "{}: missing `; passes:`", fixture.name);
    }
}
