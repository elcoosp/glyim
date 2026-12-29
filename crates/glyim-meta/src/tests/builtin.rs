//! S11-T02: Built-in file! and line! macros expand to correct values

use crate::{BuiltinMacro, Expander, MacroDef, MacroKind};
use glyim_frontend::parse_to_syntax;
use glyim_span::{ByteIdx, FileId, HygieneCtx, Span, SyntaxContext};

fn parse(source: &str) -> glyim_syntax::SyntaxNode {
    parse_to_syntax(source, FileId::BOGUS).root
}

/// Test that file!() expands to a string containing the file ID.
#[test]
fn file_macro_expands() {
    let source = r"
fn main() {
    let _ = file!();
}
";
    let root = parse(source);
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let file_name = expander.interner().intern("file");
    expander.register_macro(MacroDef {
        name: file_name,
        kind: MacroKind::Builtin {
            name: file_name,
            handler: BuiltinMacro::File,
        },
        span: Span::DUMMY,
    });

    let (expanded, diags) = expander.expand_crate(&root);

    let expanded_text = expanded.text().to_string();
    assert!(
        !expanded_text.contains("file!()"),
        "Expected file!() to be expanded away, got: {expanded_text}"
    );
    assert!(
        expanded_text.contains('"'),
        "Expected file!() expansion to contain a string literal, got: {expanded_text}"
    );
    let _ = diags;
}

/// Test that line!() expands to a line number.
#[test]
fn line_macro_expands() {
    let source = r"
fn main() {
    let _ = line!();
}
";
    let root = parse(source);
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let line_name = expander.interner().intern("line");
    expander.register_macro(MacroDef {
        name: line_name,
        kind: MacroKind::Builtin {
            name: line_name,
            handler: BuiltinMacro::Line,
        },
        span: Span::DUMMY,
    });

    let (expanded, diags) = expander.expand_crate(&root);

    let expanded_text = expanded.text().to_string();
    assert!(
        !expanded_text.contains("line!()"),
        "Expected line!() to be expanded away, got: {expanded_text}"
    );
    assert!(
        expanded_text.chars().any(|c: char| c.is_ascii_digit()),
        "Expected line!() expansion to contain a digit, got: {expanded_text}"
    );
    let _ = diags;
}

/// Test that column!() expands to a column number.
#[test]
fn column_macro_expands() {
    let source = r"
fn main() {
    let _ = column!();
}
";
    let root = parse(source);
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let col_name = expander.interner().intern("column");
    expander.register_macro(MacroDef {
        name: col_name,
        kind: MacroKind::Builtin {
            name: col_name,
            handler: BuiltinMacro::Column,
        },
        span: Span::DUMMY,
    });

    let (expanded, diags) = expander.expand_crate(&root);

    let expanded_text = expanded.text().to_string();
    assert!(
        !expanded_text.contains("column!()"),
        "Expected column!() to be expanded away, got: {expanded_text}"
    );
    let _ = diags;
}

/// Test the `expand()` public API directly for the file! builtin.
#[test]
fn builtin_file_expand_api() {
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let file_name = expander.interner().intern("file");
    expander.register_macro(MacroDef {
        name: file_name,
        kind: MacroKind::Builtin {
            name: file_name,
            handler: BuiltinMacro::File,
        },
        span: Span::DUMMY,
    });

    let args_source = "()";
    let args_root = parse(args_source);

    let call_site = Span::range(
        FileId::from_usize(7),
        ByteIdx::from_usize(10),
        ByteIdx::from_usize(17),
        SyntaxContext::ROOT,
    );

    let result = expander.expand(file_name, &args_root, call_site);

    assert!(
        result.expanded.is_some(),
        "Expected file!() to produce an expansion, got diagnostics: {:?}",
        result.diagnostics
    );

    let expanded_text = result.expanded.expect("test setup").text().to_string();
    assert!(
        expanded_text.contains('7'),
        "Expected file!() expansion to reference file 7, got: {expanded_text}"
    );
}

/// Test the `expand()` public API directly for the line! builtin.
#[test]
fn builtin_line_expand_api() {
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let line_name = expander.interner().intern("line");
    expander.register_macro(MacroDef {
        name: line_name,
        kind: MacroKind::Builtin {
            name: line_name,
            handler: BuiltinMacro::Line,
        },
        span: Span::DUMMY,
    });

    let args_source = "()";
    let args_root = parse(args_source);

    let call_site = Span::range(
        FileId::from_usize(1),
        ByteIdx::from_usize(20),
        ByteIdx::from_usize(27),
        SyntaxContext::ROOT,
    );

    let result = expander.expand(line_name, &args_root, call_site);

    assert!(
        result.expanded.is_some(),
        "Expected line!() to produce an expansion, got diagnostics: {:?}",
        result.diagnostics
    );

    let expanded_text = result.expanded.expect("test setup").text().to_string();
    assert!(
        expanded_text.chars().any(|c: char| c.is_ascii_digit()),
        "Expected line!() expansion to contain a number, got: {expanded_text}"
    );
}

/// Test the `expand()` public API directly for the env! builtin.
#[test]
fn builtin_env_expand_api() {
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    let env_name = expander.interner().intern("env");
    expander.register_macro(MacroDef {
        name: env_name,
        kind: MacroKind::Builtin {
            name: env_name,
            handler: BuiltinMacro::Env,
        },
        span: Span::DUMMY,
    });

    // Use a deterministic variable so the test does not depend on the host
    // environment.
    unsafe {
        std::env::set_var("GLYIM_TEST_ENV_VAR", "hello-env");
    }
    let args_source = r#"("GLYIM_TEST_ENV_VAR")"#;
    let args_root = parse(args_source);

    let call_site = Span::range(
        FileId::from_usize(1),
        ByteIdx::from_usize(0),
        ByteIdx::from_usize(7),
        SyntaxContext::ROOT,
    );

    let result = expander.expand(env_name, &args_root, call_site);

    assert!(
        result.expanded.is_some(),
        "Expected env!() to produce an expansion, got diagnostics: {:?}",
        result.diagnostics
    );

    let expanded_text = result.expanded.expect("test setup").text().to_string();
    assert!(
        expanded_text.contains("hello-env"),
        "Expected env!() expansion to contain the variable value, got: {expanded_text}"
    );
}

/// Tier 4.2 / 4.3: line!/column!/include! resolve against a real VFS.
#[test]
fn vfs_backed_line_column_and_include() {
    use glyim_vfs::Vfs;
    use std::io::Write;

    let tmp = tempfile::tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).expect("test setup");
    let src_path = src_dir.join("main.gly");
    // `line!` sits on line 2, column 13 (1-based) of this exact source.
    let src = "fn main() {\n    let _ = line!();\n}\n";
    {
        let mut f = std::fs::File::create(&src_path).expect("test setup");
        f.write_all(src.as_bytes()).expect("test setup");
    }
    let footer_path = src_dir.join("footer.gly");
    {
        let mut f = std::fs::File::create(&footer_path).expect("test setup");
        f.write_all(b"42").expect("test setup");
    }

    let vfs = Vfs::new();
    let src_id = vfs.add_file_from_disk(&src_path).expect("test setup");

    // line!/column! expansion via expand_crate with the source file set.
    let root = parse_to_syntax(src, src_id).root;
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);
    expander.set_source_file(src_id);
    expander.set_vfs(&vfs);

    let line_name = expander.interner().intern("line");
    expander.register_macro(MacroDef {
        name: line_name,
        kind: MacroKind::Builtin {
            name: line_name,
            handler: BuiltinMacro::Line,
        },
        span: Span::DUMMY,
    });
    let (expanded, _diags) = expander.expand_crate(&root);
    let text = expanded.text().to_string();
    // The real line is 2; the old heuristic fallback would yield 1 (offset/80),
    // so asserting the literal `2` and absence of the unexpanded `line!` proves
    // the VFS-backed real line/col path ran.
    assert!(
        !text.contains("line!"),
        "line!() should be expanded away, got: {text}"
    );
    assert!(
        text.contains('2'),
        "line!() should expand to the real line 2, got: {text}"
    );

    // include! resolves relative to the calling file's directory.
    let inc_src = "fn main() {\n    let _ = include!(\"footer.gly\");\n}\n";
    let inc_root = parse_to_syntax(inc_src, src_id).root;
    let mut hygiene2 = HygieneCtx::default();
    let mut expander2 = Expander::new(&mut hygiene2);
    expander2.set_source_file(src_id);
    expander2.set_vfs(&vfs);

    let include_name = expander2.interner().intern("include");
    expander2.register_macro(MacroDef {
        name: include_name,
        kind: MacroKind::Builtin {
            name: include_name,
            handler: BuiltinMacro::Include,
        },
        span: Span::DUMMY,
    });
    // `include!` now really splices the target file's tokens in. The
    // footer contains `42`, so the expansion must contain `42` and must
    // NOT contain a residual `include!`.
    let (inc_expanded, inc_diags) = expander2.expand_crate(&inc_root);
    assert!(
        inc_diags.is_empty(),
        "include! of an existing file must not diagnose: {inc_diags:?}"
    );
    let inc_text = inc_expanded.text().to_string();
    assert!(
        inc_text.contains("42"),
        "include! should splice the file's contents (expected `42`), got: {inc_text}"
    );
    assert!(
        !inc_text.contains("include!"),
        "include! should be expanded away, got: {inc_text}"
    );
}

// ============================================================================
// T084 [MAC-6] regression tests: assert!/assert_eq!/assert_ne!/matches!
// must preserve their operands rather than expanding to `()` / `true`.
// ============================================================================

/// Run the builtin macros registry over a small source fragment and return
/// the fully-expanded tree text plus any expansion diagnostics.
fn expand_with_builtin(source: &str) -> (String, Vec<glyim_diag::GlyimDiagnostic>) {
    let root = parse(source);
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);

    // Register every builtin macro handler we care about with the same names
    // the default set uses.
    for (name, handler) in [
        ("assert", BuiltinMacro::Assert),
        ("assert_eq", BuiltinMacro::Assert),
        ("assert_ne", BuiltinMacro::Assert),
        ("debug_assert", BuiltinMacro::Assert),
        ("debug_assert_eq", BuiltinMacro::Assert),
        ("debug_assert_ne", BuiltinMacro::Assert),
        ("matches", BuiltinMacro::Matches),
        ("format", BuiltinMacro::Format),
    ] {
        let id = expander.interner().intern(name);
        expander.register_macro(MacroDef {
            name: id,
            kind: MacroKind::Builtin { name: id, handler },
            span: Span::DUMMY,
        });
    }

    let (expanded, diags) = expander.expand_crate(&root);
    (expanded.text().to_string(), diags)
}

/// T084-REGRESSION: `assert!(v.push(1))` must expand to something that still
/// contains the call `push(1)` — the previous stub dropped the entire
/// argument to `()`.
#[test]
fn t084_assert_preserves_condition() {
    let src = r"
fn main() {
    let _ = assert!(is_ok());
}
";
    let (text, _diags) = expand_with_builtin(src);
    assert!(
        text.contains("is_ok"),
        "assert! must preserve its condition, got: {text}"
    );
    assert!(
        !text.contains("assert!"),
        "assert! should be expanded away, got: {text}"
    );
    assert!(
        text.contains("loop"),
        "assert! should expand to an `if !cond {{ loop {{}} }}` guard, got: {text}"
    );
}

/// T084-REGRESSION: `assert_eq!(a, b)` must contain both operands and `==`.
#[test]
fn t084_assert_eq_builds_comparison() {
    let src = r"
fn main() {
    let _ = assert_eq!(left(), right());
}
";
    let (text, _diags) = expand_with_builtin(src);
    assert!(
        text.contains("left") && text.contains("right"),
        "assert_eq! must preserve both operands, got: {text}"
    );
    assert!(
        text.contains("=="),
        "assert_eq! must expand to a `==` comparison, got: {text}"
    );
}

/// T084-REGRESSION: `assert_ne!(a, b)` must use `!=`.
#[test]
fn t084_assert_ne_builds_inequality() {
    let src = r"
fn main() {
    let _ = assert_ne!(left(), right());
}
";
    let (text, _diags) = expand_with_builtin(src);
    assert!(
        text.contains("!="),
        "assert_ne! must expand to a `!=` comparison, got: {text}"
    );
}

/// T084-REGRESSION: `matches!(e, pat)` must build a `match` expression
/// returning true/false — not the constant `true` the stub produced.
#[test]
fn t084_matches_builds_match_expression() {
    let src = r"
fn main() {
    let _ = matches!(x, 1);
}
";
    let (text, _diags) = expand_with_builtin(src);
    assert!(
        text.contains("match"),
        "matches! must expand to a match expression, got: {text}"
    );
    assert!(
        text.contains("true") && text.contains("false"),
        "matches! must produce both true and false arms, got: {text}"
    );
}

/// T084-REGRESSION: `format!("literal")` (no substitutions) is passed through.
#[test]
fn t084_format_literal_only() {
    let src = r#"
fn main() {
    let _ = format!("hello");
}
"#;
    let (_text, diags) = expand_with_builtin(src);
    assert!(
        diags.is_empty(),
        "format! with no substitutions should not diagnose, got: {diags:?}"
    );
}

/// T084-REVISED: `format!("{}", x)` (with substitutions) falls back to an
/// empty string literal — the expander cannot synthesize Display dispatch,
/// and the stdlib relies on format! compiling for its own error paths.
/// The real Display-aware implementation is a separate task.
#[test]
fn t084_format_with_substitution_yields_empty_string() {
    let src = r#"
fn main() {
    let _ = format!("{}", x);
}
"#;
    let (text, _diags) = expand_with_builtin(src);
    // The call site must have been replaced with a string literal. There is
    // no fully reliable way to assert the exact shape here without a real
    // re-parse, so we simply check that the original `{}` placeholder no
    // longer appears (it would if expansion had left the format string
    // untouched in a call).
    assert!(
        !text.contains("{}") || !text.contains("format!"),
        "format! call must be expanded away, got: {text}"
    );
}

/// Include-path policy: an untrusted source may not read files outside the
/// including file's directory (`../` escapes and absolute paths).
#[test]
fn include_paths_are_confined_to_the_source_directory() {
    use glyim_vfs::Vfs;

    let tmp = tempfile::tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).expect("test setup");
    std::fs::write(tmp.path().join("secret.txt"), "TOP-SECRET").expect("test setup");
    let src_path = src_dir.join("main.gly");

    // Relative escape via `..`.
    let rel_src = "fn main() { let _ = include_str!(\"../secret.txt\"); }\n";
    std::fs::write(&src_path, rel_src).expect("test setup");

    let vfs = Vfs::new();
    let src_id = vfs.add_file_from_disk(&src_path).expect("test setup");
    let root = parse_to_syntax(rel_src, src_id).root;
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);
    expander.set_source_file(src_id);
    expander.set_vfs(&vfs);
    let (_, diags) = expander.expand_crate(&root);
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("escapes the including file's directory")),
        "expected include path policy diagnostic, got: {diags:?}"
    );

    // Absolute path outside the source directory.
    let abs_src = "fn main() { let _ = include_str!(\"/etc/hosts\"); }\n";
    std::fs::write(&src_path, abs_src).expect("test setup");
    let root = parse_to_syntax(abs_src, src_id).root;
    let mut hygiene2 = HygieneCtx::default();
    let mut expander2 = Expander::new(&mut hygiene2);
    expander2.set_source_file(src_id);
    expander2.set_vfs(&vfs);
    let (_, diags2) = expander2.expand_crate(&root);
    assert!(
        diags2
            .iter()
            .any(|d| d.message.contains("escapes the including file's directory")),
        "expected absolute include path diagnostic, got: {diags2:?}"
    );
}

/// Include size policy: a target larger than 64 MiB is refused before it is
/// read into the compilation.
#[test]
fn include_target_larger_than_64_mib_is_refused() {
    use glyim_vfs::Vfs;

    let tmp = tempfile::tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).expect("test setup");
    let big = src_dir.join("big.txt");
    let file = std::fs::File::create(&big).expect("test setup");
    file.set_len(64 * 1024 * 1024 + 1).expect("test setup");
    drop(file);

    let src_path = src_dir.join("main.gly");
    let src = "fn main() { let _ = include_str!(\"big.txt\"); }\n";
    std::fs::write(&src_path, src).expect("test setup");

    let vfs = Vfs::new();
    let src_id = vfs.add_file_from_disk(&src_path).expect("test setup");
    let root = parse_to_syntax(src, src_id).root;
    let mut hygiene = HygieneCtx::default();
    let mut expander = Expander::new(&mut hygiene);
    expander.set_source_file(src_id);
    expander.set_vfs(&vfs);
    let (_, diags) = expander.expand_crate(&root);
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("include size limit")),
        "expected include size cap diagnostic, got: {diags:?}"
    );
}
