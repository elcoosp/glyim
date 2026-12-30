//! Ninth round of focused tests for surviving RG-08 mutants.

use glyim_span::FileId;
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

fn no_errors(src: &str) {
    let out = compile(src);
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| matches!(d.severity, glyim_diag::DiagSeverity::Error)),
        "expected no error diagnostics, got: {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

// ---- match guard subtrees: every expression shape keeps its binding in scope ----

#[test]
fn guard_block_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if { y > 0 } => 1, _ => 0 }; }");
}

#[test]
fn guard_if_expr_has_binding_in_scope() {
    ok(
        "fn main() { let x = 1; let _ = match x { y if (if y > 0 { true } else { false }) => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_while_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if { while false { } y > 0 } => 1, _ => 0 }; }");
}

#[test]
fn guard_loop_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if { loop { break; } y > 0 } => 1, _ => 0 }; }");
}

#[test]
fn guard_for_expr_has_binding_in_scope() {
    ok(
        "fn main() { let x = 1; let _ = match x { y if { for i in 0..1 { let _ = i; } y > 0 } => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_nested_match_has_binding_in_scope() {
    ok(
        "fn main() { let x = 1; let _ = match x { y if (match y { 0 => true, _ => false }) => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_method_call_has_binding_in_scope() {
    ok(
        "fn main() { let v: Vec<i32> = Vec::new(); let _ = match v { w if w.len() > 0 => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_field_access_has_binding_in_scope() {
    ok(
        "struct S { a: i32 } fn main() { let s = S { a: 1 }; let _ = match s { q if q.a > 0 => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_index_expr_has_binding_in_scope() {
    ok("fn main() { let a = [1, 2]; let _ = match a { b if b[0] > 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_unary_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if -y < 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_cast_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if (y as i64) > 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_ref_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if *(&y) > 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_assign_expr_has_binding_in_scope() {
    ok(
        "fn main() { let x = 1; let _ = match x { y if { let mut z = 0; z = y; z > 0 } => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_closure_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if (|| y > 0)() => 1, _ => 0 }; }");
}

#[test]
fn guard_array_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if [y, 1][0] > 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_tuple_expr_has_binding_in_scope() {
    ok("fn main() { let x = 1; let _ = match x { y if (y, 1).0 > 0 => 1, _ => 0 }; }");
}

#[test]
fn guard_struct_literal_has_binding_in_scope() {
    ok(
        "struct S { v: i32 } fn main() { let x = 1; let _ = match x { y if (S { v: y }).v > 0 => 1, _ => 0 }; }",
    );
}

#[test]
fn guard_return_in_closure_has_binding_in_scope() {
    ok(
        "fn f(x: i32) -> bool { match x { y if { return y > 0; } => true, _ => false } } fn main() {}",
    );
}

// ---- string concatenation gate: Add branch on unresolved / non-string operands ----

#[test]
fn string_plus_string_is_typed() {
    no_errors(r#"fn main() { let s: String = "a".to_string() + "b".to_string(); let _ = s; }"#);
}

#[test]
fn non_add_binary_on_strings_is_typed() {
    ok(r#"fn main() { let s = "a"; let _ = s - s; }"#);
}

#[test]
fn add_on_unresolved_generic_operands_is_typed() {
    ok("fn f<T>(x: T) { let _ = x + x; } fn main() {}");
}
