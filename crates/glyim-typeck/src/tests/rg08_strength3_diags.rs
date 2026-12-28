//! Third-round diagnostic-path tests: each asserts a specific message emitted
//! by a survivor-prone branch in the type checker.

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

// ---- call / method diagnostics ----

#[test]
fn missing_function_call_is_unresolved() {
    bad("fn main() { missing(); }", "unresolved name `missing`");
}

#[test]
fn calling_integer_is_non_function() {
    bad("fn main() { let x = 1; x(); }", "call to non-function type");
}

#[test]
fn calling_bool_is_non_function() {
    bad(
        "fn main() { let x = true; x(); }",
        "call to non-function type",
    );
}

#[test]
fn unknown_method_on_primitive() {
    bad(
        "fn main() { let x = 1; let _ = x.nope(); }",
        "no method `nope` found for type",
    );
}

#[test]
fn trait_method_path_wrong_receiver() {
    bad(
        "trait T { fn f(&self); } fn main() { T::f(1); }",
        "no impl of trait method `f` found for receiver type",
    );
}

#[test]
fn unsafe_fn_call_outside_unsafe_is_diagnosed() {
    bad(
        "unsafe fn f() {} fn main() { f(); }",
        "call to unsafe function `f` outside of an `unsafe` block",
    );
}

#[test]
fn trait_method_used_as_value_is_rejected() {
    bad(
        "trait T { fn f(&self); } fn main() { let _ = T::f; }",
        "used as a value",
    );
}

// ---- field / index / cast diagnostics ----

#[test]
fn field_access_on_integer_errors() {
    bad(
        "fn main() { let x = 1; let _ = x.foo; }",
        "field access on non-ADT, non-tuple type",
    );
}

#[test]
fn no_field_on_tuple_errors() {
    bad(
        "fn main() { let t = (1, true); let _ = t.foo; }",
        "no field `foo` on tuple",
    );
}

#[test]
fn index_must_have_integer_type() {
    bad(
        "fn main() { let a = [1, 2]; let i = true; let _ = a[i]; }",
        "index expression must have integer type",
    );
}

#[test]
fn invalid_cast_is_reported() {
    bad("fn main() { let _ = \"a\" as i32; }", "invalid cast");
}

#[test]
fn string_cast_to_integer_is_invalid() {
    bad("fn main() { let _ = \"a\" as i32; }", "invalid cast");
}

// ---- struct and variant literal diagnostics ----

#[test]
fn struct_literal_unknown_field_errors() {
    bad(
        "struct S { x: i32 } fn main() { let _ = S { x: 1, y: 2 }; }",
        "no field `y` on struct",
    );
}

#[test]
fn struct_literal_missing_field_errors() {
    bad(
        "struct S { x: i32 } fn main() { let _ = S {}; }",
        "missing field(s) in struct literal `S`: x",
    );
}

#[test]
fn variant_constructor_unknown_field_errors() {
    bad(
        "enum E { A { x: i32 } } fn main() { let _ = E::A { x: 1, y: 2 }; }",
        "no field `y` on variant",
    );
}

#[test]
fn variant_constructor_missing_field_errors() {
    bad(
        "enum E { A { x: i32 } } fn main() { let _ = E::A {}; }",
        "missing field `x` in variant constructor",
    );
}

// ---- pattern diagnostics ----

#[test]
fn variant_pattern_on_integer_scrutinee_errors() {
    bad(
        "enum E { A } fn main() { match 1 { E::A => {} } }",
        "pattern is a variant of `E`, but scrutinee is",
    );
}

#[test]
fn slice_pattern_on_integer_errors() {
    bad(
        "fn main() { match 1 { [a] => { let _ = a; } } }",
        "slice pattern requires array or slice type",
    );
}

#[test]
fn slice_pattern_arity_mismatch_errors() {
    bad(
        "fn main() { let a = [1, 2, 3]; match a { [x, y] => { let _ = (x, y); } } }",
        "slice pattern matches 2 element(s) but array has 3 element(s)",
    );
}

#[test]
fn unresolved_struct_pattern_errors() {
    bad(
        "fn main() { match 1 { Nope { x } => { let _ = x; } } }",
        "unresolved struct `Nope`",
    );
}

#[test]
fn const_path_pattern_is_unsupported() {
    bad(
        "const C: i32 = 1; fn main() { match 1 { C => {} } }",
        "unsupported path pattern",
    );
}

// ---- type conversion diagnostics ----

#[test]
fn unresolved_parameter_type_errors() {
    bad("fn f(x: Nope) {} fn main() {}", "unresolved type `Nope`");
}

#[test]
fn wrong_generic_type_argument_count_errors() {
    bad(
        "struct S<T> { x: T } fn f(x: S<i32, bool>) {} fn main() {}",
        "expects 1 type argument(s), found 2",
    );
}

#[test]
fn dyn_non_trait_inner_type_errors() {
    bad(
        "fn f(x: dyn i32) {} fn main() {}",
        "cannot find trait `i32` in this scope",
    );
}

#[test]
fn dyn_unknown_trait_errors() {
    bad(
        "fn f(x: dyn Nope) {} fn main() {}",
        "cannot find trait `Nope` in this scope",
    );
}

#[test]
fn dyn_generic_method_not_object_safe() {
    bad(
        "trait T { fn f<U>(&self); } fn f(x: dyn T) {} fn main() {}",
        "cannot be made into an object because method `f` has generic type parameters",
    );
}

#[test]
fn dyn_by_value_self_not_object_safe() {
    bad(
        "trait T { fn f(self); } fn f(x: dyn T) {} fn main() {}",
        "cannot be made into an object because method `f` takes `self` by value",
    );
}

#[test]
fn dyn_no_receiver_not_object_safe() {
    bad(
        "trait T { fn f(); } fn f(x: dyn T) {} fn main() {}",
        "cannot be made into an object because method `f` has no receiver",
    );
}

#[test]
fn dyn_unconstrained_assoc_type_ok() {
    ok("trait T { type A; fn f(&self); } fn f(x: dyn T) {} fn main() {}");
}

#[test]
fn where_clause_unknown_trait_errors() {
    bad(
        "fn f() where i32: Nope {} fn main() {}",
        "unresolved trait `Nope` in where clause",
    );
}

// ---- older-item-pass diagnostics ----

#[test]
fn static_initializer_calling_fn_errors() {
    bad(
        "fn f() -> i32 { 1 } static S: i32 = f(); fn main() {}",
        "const evaluation error",
    );
}

#[test]
fn trait_impl_missing_method_ok() {
    ok("trait T { fn f(&self); } struct S; impl T for S {} fn main() {}");
}

// ---- post-fulfillment type-annotation-needed diagnostics ----

#[test]
fn unconstrained_result_ctor_needs_annotation() {
    bad(
        "fn main() { let _ = Result::Ok(5); }",
        "type annotations needed",
    );
}

#[test]
fn unconstrained_unit_variant_needs_annotation() {
    bad(
        "fn main() { let _ = Option::None; }",
        "type annotations needed",
    );
}

#[test]
fn annotated_result_ctor_ok() {
    ok("fn main() { let _: Result<i32, bool> = Result::Ok(5); }");
}

#[test]
fn annotated_option_none_ok() {
    ok("fn main() { let x: Option<i32> = Option::None; let _ = x; }");
}

// ---- primitive associated constants and literal suffixes ----

#[test]
fn primitive_assoc_consts_have_correct_types() {
    ok(
        "fn main() { let _: i32 = i32::MAX; let _: u8 = u8::MIN; let _: f64 = f64::INFINITY; let _: f32 = f32::NAN; let _: usize = usize::MAX; }",
    );
}

#[test]
fn primitive_assoc_const_wrong_type_errors() {
    bad(
        "fn main() { let _: bool = i32::MAX; }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn primitive_assoc_const_unknown_name_unresolved() {
    bad("fn main() { let _ = i32::NOPE; }", "unresolved value path");
}

#[test]
fn float_literal_infers_f32_context() {
    ok("fn main() { let x: f32 = 1.0; let _ = x; }");
}

#[test]
fn integer_literal_infers_u64_context() {
    ok("fn main() { let x: u64 = 5; let _ = x; }");
}

#[test]
fn explicit_wrong_literal_suffix_errors() {
    bad(
        "fn main() { let x: u64 = 5i32; let _ = x; }",
        "mismatched types: i32 vs u64",
    );
}

#[test]
fn suffixed_unsigned_literal_ok() {
    ok("fn main() { let x: u8 = 255u8; let _ = x; }");
}

#[test]
fn char_and_bool_literals_typed() {
    ok("fn main() { let c: char = 'a'; let b: bool = true; let _ = (c, b); }");
}
