//! Pattern type-checking coverage: every `check_pat` arm and sub-pattern
//! shape exercised through the real pipeline.

use glyim_span::FileId;
use glyim_test::assert_diag_contains;
use glyim_test::harness::compiler::{CompileOutput, PipelineCompiler, TestCompiler};
use glyim_test::mock::MockCodegen;
use std::sync::Arc;

fn compile(src: &str) -> CompileOutput {
    let backend = Arc::new(MockCodegen::new());
    PipelineCompiler::new(backend).compile(
        src,
        std::path::Path::new("test.g"),
        FileId::from_usize(1),
        &[],
    )
}

fn ok(src: &str) {
    let out = compile(src);
    assert!(
        out.diagnostics.is_empty(),
        "expected clean compile, got: {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

fn bad(src: &str, needle: &str) {
    let out = compile(src);
    assert!(
        !out.diagnostics.is_empty(),
        "expected a diagnostic containing {needle:?}"
    );
    assert_diag_contains(&out.diagnostics, needle);
}

#[test]
fn integer_literal_and_wildcard_patterns() {
    ok("fn main() { let x = 1; match x { 0 => {}, 1 => {}, _ => {} } }");
}

#[test]
fn range_pattern_compiles() {
    ok("fn main() { let x = 1; match x { 0..=5 => {}, _ => {} } }");
}

#[test]
fn tuple_pattern_compiles() {
    ok("fn main() { let t = (1, true); match t { (a, b) => { let _ = (a, b); } } }");
}

#[test]
fn array_pattern_exact_len_compiles() {
    ok("fn main() { let a = [1, 2, 3]; match a { [x, y, z] => { let _ = (x, y, z); }, _ => {} } }");
}

#[test]
fn array_pattern_with_rest_compiles() {
    ok("fn main() { let a = [1, 2, 3]; match a { [x, .., z] => { let _ = (x, z); }, _ => {} } }");
}

#[test]
fn slice_pattern_over_slice_compiles() {
    ok("fn f(s: &[i32]) { match s { [x, ..] => { let _ = x; }, _ => {} } } fn main() {}");
}

#[test]
fn struct_pattern_with_rest_compiles() {
    ok(
        "struct S { x: i32, y: i32 } fn main() { let s = S { x: 1, y: 2 }; match s { S { x, .. } => { let _ = x; } } }",
    );
}

#[test]
fn struct_pattern_explicit_fields_compiles() {
    ok(
        "struct S { x: i32, y: bool } fn main() { let s = S { x: 1, y: true }; match s { S { x: a, y: b } => { let _ = (a, b); } } }",
    );
}

#[test]
fn enum_variant_tuple_pattern_compiles() {
    ok(
        "enum E { A(i32), B } fn main() { let e = E::A(1); match e { E::A(v) => { let _ = v; }, E::B => {} } }",
    );
}

#[test]
fn enum_variant_record_pattern_compiles() {
    ok(
        "enum E { A { x: i32 } } fn main() { let e = E::A { x: 1 }; match e { E::A { x } => { let _ = x; } } }",
    );
}

#[test]
fn option_variant_patterns_compile() {
    ok(
        "fn main() { let o = Option::Some(1); match o { Option::Some(v) => { let _ = v; }, Option::None => {} } }",
    );
}

#[test]
fn result_variant_patterns_compile() {
    ok(
        "fn main() { let r: Result<i32, bool> = Result::Ok(1); match r { Result::Ok(v) => { let _ = v; }, Result::Err(e) => { let _ = e; } } }",
    );
}

#[test]
fn binding_with_ref_keyword_compiles() {
    ok("fn main() { let x = 1; match x { ref a => { let _ = *a; } } }");
}

#[test]
fn binding_with_mut_ref_keyword_compiles() {
    ok("fn main() { let mut x = 1; match x { ref mut a => { *a = 2; } } }");
}

#[test]
fn mut_binding_pattern_compiles() {
    ok("fn main() { let x = 1; match x { mut a => { a = 2; let _ = a; } } }");
}

#[test]
fn guarded_pattern_compiles() {
    ok("fn main() { let x = 1; match x { a if a > 0 => { let _ = a; }, _ => {} } }");
}

#[test]
fn or_pattern_compiles() {
    ok("fn main() { let x = 1; match x { 1 | 2 => {}, _ => {} } }");
}

#[test]
fn let_tuple_destructuring_compiles() {
    ok("fn main() { let (a, b) = (1, true); let _ = (a, b); }");
}

#[test]
fn let_struct_destructuring_compiles() {
    ok(
        "struct S { x: i32, y: i32 } fn main() { let S { x, y } = S { x: 1, y: 2 }; let _ = (x, y); }",
    );
}

#[test]
fn let_array_destructuring_compiles() {
    ok("fn main() { let [a, b] = [1, 2]; let _ = (a, b); }");
}

#[test]
fn module_qualified_variant_pattern_compiles() {
    ok(
        "mod m { pub enum E { A(i32), B } } fn main() { let e = m::E::A(1); match e { m::E::A(v) => { let _ = v; }, m::E::B => {} } }",
    );
}

#[test]
fn pattern_scoped_binding_shadows_outer() {
    ok("fn main() { let x = 1; match x { x => { let _ = x + 1; } } }");
}

#[test]
fn binding_subpattern_type_mismatch_errors() {
    bad(
        "fn main() { let x = 1; match x { a @ true => { let _ = a; } } }",
        "mismatched types",
    );
}

#[test]
fn exhaustive_match_all_variant_styles_compiles() {
    ok(
        "enum E { A(i32), B { x: i32 }, C } fn main() { let e = E::C; match e { E::A(_) => {}, E::B { x: _ } => {}, E::C => {} } }",
    );
}

#[test]
fn non_exhaustive_match_reports_all_missing_variants() {
    bad(
        "enum E { A(i32), B { x: i32 }, C } fn main() { let e = E::C; match e { E::C => {} } }",
        "non-exhaustive match: missing variants `A`, `B`",
    );
}

#[test]
fn wildcard_match_covers_all_variants() {
    ok("enum E { A(i32), B } fn main() { let e = E::B; match e { _ => {} } }");
}

#[test]
fn or_pattern_covers_variants() {
    ok("enum E { A, B, C } fn main() { let e = E::C; match e { E::A | E::B => {}, E::C => {} } }");
}

#[test]
fn binding_with_subpattern_covers_variants() {
    ok(
        "enum E { A(i32), B } fn main() { let e = E::A(1); match e { E::A(v) => { let _ = v; }, _ => {} } }",
    );
}
