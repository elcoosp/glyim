//! GSX blueprint static minting in the driver (slice c): a program with
//! a GSX view produces minted synthetic `StaticRef` blueprint constants
//! on the pipeline output (`MirCompilation`); a program without GSX
//! produces none. Minting is additive — the SSR bodies are unchanged
//! (pinned implicitly by the existing GSX run-pass fixtures, which this
//! slice does not touch).

use glyim_db::{CrateConfig, Database};
use glyim_mir::MirConstKind;
use glyim_pipeline::compile_file_to_mir;

fn fixture_path(name: &str, source: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir();
    let path = dir.join(format!(
        "glyim_gsx_blueprint_{}_{}_{}.g",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&path, source).expect("write fixture");
    path
}

fn test_db() -> Database {
    Database::new(CrateConfig {
        name: "gsx_blueprint_mint".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    })
}

fn compile(source: &str, name: &str) -> glyim_pipeline::MirCompilation {
    let path = fixture_path(name, source);
    let mut db = test_db();
    compile_file_to_mir(&mut db, &path, 0).expect("fixture compiles")
}

#[test]
fn static_gsx_view_mints_one_synthetic_blueprint_static() {
    let compilation = compile(
        "fn main() {\n    let _view = <p class=\"greeting\">\"hello\"</p>;\n}\n",
        "static_view",
    );
    assert_eq!(
        compilation.gsx_blueprint_statics.len(),
        1,
        "one static view root mints exactly one blueprint static"
    );
    let minted = &compilation.gsx_blueprint_statics[0];
    let MirConstKind::StaticRef {
        def_id,
        is_mut,
        init,
    } = &minted.kind
    else {
        panic!(
            "expected a StaticRef blueprint const, got {:?}",
            minted.kind
        );
    };
    assert!(def_id.is_synthetic(), "minted id must be synthetic");
    assert_eq!(def_id.synthetic_index(), Some(0));
    assert!(!is_mut, "blueprint statics are immutable");
    let MirConstKind::Aggregate(parts) = &init.kind else {
        panic!("expected the blueprint Aggregate initializer");
    };
    assert_eq!(parts.len(), 3, "ops/strs/slot-count triple");
    assert!(
        glyim_lower::gsx_blueprint::minted_op_words(minted).is_some_and(|words| !words.is_empty()),
        "a <p> view must encode a non-empty op stream"
    );
}

#[test]
fn nested_gsx_view_mints_only_the_root() {
    // HIR lowering peels nested elements into arena twins; the nested
    // <h1> must not mint a second, nested-only blueprint.
    let compilation = compile(
        "fn main() {\n    let _view = <section class=\"counter\"><h1>\"hi\"</h1></section>;\n}\n",
        "nested_view",
    );
    assert_eq!(
        compilation.gsx_blueprint_statics.len(),
        1,
        "nested elements are part of the root blueprint, got {:?}",
        compilation
            .gsx_blueprint_statics
            .iter()
            .map(|c| glyim_lower::gsx_blueprint::minted_op_words(c))
            .collect::<Vec<_>>()
    );
}

#[test]
fn fragment_gsx_view_mints_blueprint_static() {
    // Fragment roots bridge like elements (the `allow_holes` fallback
    // for dynamic views is unreachable without stdlib in this harness:
    // typeck hand-off diagnostics abort before `LowerPhase`).
    let compilation = compile(
        "fn main() {\n    let _frag = <><p>\"a\"</p><p>\"b\"</p></>;\n}\n",
        "fragment_view",
    );
    assert_eq!(
        compilation.gsx_blueprint_statics.len(),
        1,
        "a fragment view mints exactly one blueprint static"
    );
    let minted = &compilation.gsx_blueprint_statics[0];
    assert!(
        matches!(&minted.kind, MirConstKind::StaticRef { def_id, .. } if def_id.is_synthetic()),
        "fragment view must mint a synthetic StaticRef, got {:?}",
        minted.kind
    );
}

#[test]
fn program_without_gsx_mints_no_blueprint_statics() {
    let compilation = compile("fn main() -> i32 {\n    42\n}\n", "no_gsx");
    assert!(
        compilation.gsx_blueprint_statics.is_empty(),
        "no GSX views must mint nothing, got {:?}",
        compilation.gsx_blueprint_statics
    );
}
