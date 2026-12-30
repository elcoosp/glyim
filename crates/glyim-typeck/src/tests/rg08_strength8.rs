//! Eighth round of focused tests for surviving RG-08 mutants.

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

fn bad(src: &str, needle: &str) {
    let out = compile(src);
    let msgs: Vec<_> = out.diagnostics.iter().map(|d| d.message.clone()).collect();
    assert!(
        !out.diagnostics.is_empty(),
        "expected a diagnostic containing {needle:?}, got none"
    );
    assert!(
        msgs.iter().any(|m| m.contains(needle)),
        "expected diagnostic containing {needle:?}, got {msgs:?}"
    );
}

// ---- comparison_comparable defers on unresolved generic operands ----

#[test]
fn generic_struct_comparison_defers() {
    ok("struct W<T> { v: T } fn f<T>(a: W<T>, b: W<T>) { let _ = a == b; } fn main() {}");
}

#[test]
fn generic_param_comparison_defers() {
    ok("fn f<T>(a: T, b: T) { let _ = a == b; } fn main() {}");
}

#[test]
fn generic_tuple_comparison_defers() {
    ok("fn f<T>(a: (T, i32), b: (T, i32)) { let _ = a == b; } fn main() {}");
}

// ---- comparison_comparable accepts error/never operands without piling on ----

#[test]
fn comparison_of_two_error_operands_has_no_comparison_diagnostic() {
    let out = compile("fn main() { let _ = nope() == nope2(); }");
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.message.contains("comparison operator not defined")),
        "unexpected comparison diagnostic: {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

// ---- builtin to_string on references and integer types ----

#[test]
fn i32_to_string_uses_i32_helper_typed() {
    no_errors(
        "fn i32_to_string(v: i32) -> String { String::new() } fn f(x: i32) { let _: String = x.to_string(); } fn main() {}",
    );
}

#[test]
fn u16_to_string_uses_u16_helper_typed() {
    no_errors(
        "fn u16_to_string(v: u16) -> String { String::new() } fn f(x: u16) { let _: String = x.to_string(); } fn main() {}",
    );
}

#[test]
fn non_u8_slice_reference_to_string_errors() {
    bad(
        "fn f(s: &[i32]) { let _ = s.to_string(); } fn main() {}",
        "no method",
    );
}

#[test]
fn u16_slice_reference_to_string_errors() {
    bad(
        "fn f(s: &[u16]) { let _ = s.to_string(); } fn main() {}",
        "no method",
    );
}

#[test]
fn u8_slice_reference_to_string_is_typed() {
    ok("fn f(s: &[u8]) { let _: String = s.to_string(); } fn main() {}");
}

// ---- raw pointer as_ptr / as_mut_ptr keep the right mutability ----

#[test]
fn raw_mut_ptr_as_ptr_is_const() {
    ok("fn f(p: *mut u8) { let _: *const u8 = p.as_ptr(); } fn main() {}");
}

#[test]
fn raw_const_ptr_as_ptr_is_const() {
    ok("fn f(p: *const u8) { let _: *const u8 = p.as_ptr(); } fn main() {}");
}

#[test]
fn raw_const_ptr_as_mut_ptr_is_mut() {
    ok("fn f(p: *const u8) { let _: *mut u8 = p.as_mut_ptr(); } fn main() {}");
}

#[test]
fn raw_mut_ptr_as_mut_ptr_stays_mut() {
    ok("fn f(p: *mut u8) { let _: *mut u8 = p.as_mut_ptr(); } fn main() {}");
}

// ---- fn pointer argument checks are strict ----

#[test]
fn fn_pointer_bool_arg_for_i32_errors() {
    bad(
        "fn f(g: fn(i32) -> i32) { let _ = g(true); } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn fn_pointer_i64_arg_for_i32_errors() {
    bad(
        "fn f(g: fn(i32) -> i32) { let _ = g(1i64); } fn main() {}",
        "mismatched types",
    );
}

// ---- field access through a Deref impl ----

#[test]
fn field_access_through_deref_impl_is_typed() {
    no_errors(
        "struct A { x: i32 } struct B { inner: A } impl Deref for B { type Target = A; fn deref(&self) -> &A { &self.inner } } fn main() { let b = B { inner: A { x: 1 } }; let _: i32 = b.x; }",
    );
}

#[test]
fn tuple_field_out_of_range_reports_tuple_message() {
    bad(
        "fn main() { let t = (1, true); let _ = t.2; }",
        "no field `2` on tuple",
    );
}

#[test]
fn struct_missing_field_reports_struct_message() {
    bad(
        "struct S { x: i32 } fn main() { let s = S { x: 1 }; let _ = s.y; }",
        "no field `y` on type",
    );
}

// ---- module item checking (lib.rs check_fn_items_in_module) ----

#[test]
fn module_fn_body_type_error_is_reported() {
    bad(
        "mod m { pub fn f() -> i32 { true } } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn module_fn_call_wrong_arg_is_reported() {
    bad(
        "mod m { pub fn f(x: i32) {} } fn main() { m::f(true); }",
        "mismatched types",
    );
}

#[test]
fn module_enum_variant_wrong_arg_is_reported() {
    bad(
        "mod m { pub enum E { A(i32) } } fn main() { let _ = m::E::A(true); }",
        "mismatched types",
    );
}

#[test]
fn module_struct_field_wrong_type_is_reported() {
    bad(
        "mod m { pub struct S { pub x: i32 } } fn main() { let _ = m::S { x: true }; }",
        "mismatched types",
    );
}

#[test]
fn module_const_refers_to_earlier_module_const() {
    ok(
        "mod m { pub const A: i32 = 1; pub const B: i32 = A + 1; } fn main() { let _: i32 = m::B; }",
    );
}

#[test]
fn nested_module_const_refers_to_earlier_const() {
    ok(
        "mod a { pub const A: i32 = 2; pub mod b { pub const B: i32 = 1; } } fn main() { let _: i32 = a::b::B; }",
    );
}

#[test]
fn module_trait_default_method_is_callable() {
    ok(
        "mod m { pub trait T { fn f(&self) -> i32 { 1 } } pub struct S; impl T for S {} } fn main() { let s = m::S; let _: i32 = s.f(); }",
    );
}

#[test]
fn module_inherent_method_is_callable() {
    ok(
        "mod m { pub struct S; impl S { fn f(&self) -> i32 { 1 } } } fn main() { let s = m::S; let _: i32 = s.f(); }",
    );
}

#[test]
fn module_impl_method_where_clause_error_is_reported() {
    bad(
        "mod m { pub struct S; impl S { fn f<T>(&self) where i32: Nope {} } } fn main() {}",
        "unresolved trait `Nope` in where clause",
    );
}

#[test]
fn module_impl_method_where_clause_is_checked() {
    ok(
        "mod m { pub trait Tr {} pub struct S; impl S { fn f<T>(&self) where T: Tr {} } } fn main() {}",
    );
}

#[test]
fn module_multiple_statics_are_visible() {
    ok(
        "mod m { pub static A: i32 = 1; pub static B: i32 = 2; } fn main() { let _: i32 = m::A; let _: i32 = m::B; }",
    );
}

// ---- or-pattern binding consistency walks every binding shape ----

#[test]
fn or_pattern_tuple_missing_binding_errors() {
    bad(
        "fn main() { match (1, 2) { (x, y) | (x, _) => { let _ = x; }, _ => {} } }",
        "variable `y` is not bound in all patterns",
    );
}

#[test]
fn or_pattern_struct_missing_binding_errors() {
    bad(
        "struct S { a: i32, b: i32 } fn main() { let s = S { a: 1, b: 2 }; match s { S { a: x, b: y } | S { a: x, b: _ } => { let _ = x; }, _ => {} } }",
        "variable `y` is not bound in all patterns",
    );
}

#[test]
fn or_pattern_slice_missing_binding_errors() {
    bad(
        "fn main() { let a = [1, 2]; match a { [x, y] | [x, ..] => { let _ = x; }, _ => {} } }",
        "variable `y` is not bound in all patterns",
    );
}

#[test]
fn or_pattern_nested_or_bindings_are_consistent() {
    ok("fn main() { match (1, 2) { (x, _) | ((x, _) | (x, _)) => { let _ = x; }, _ => {} } }");
}

// ---- to_owned / clone builtin paths ----

#[test]
fn clone_on_tuple_is_typed() {
    ok("fn main() { let t = (1, true); let _: (i32, bool) = t.clone(); }");
}

#[test]
fn clone_on_i32_is_typed() {
    ok("fn main() { let x: i32 = 1; let _: i32 = x.clone(); }");
}

#[test]
fn clone_on_box_is_typed() {
    ok("fn main() { let b: Box<i32> = Box::new(1); let _: Box<i32> = b.clone(); }");
}

// ---- method dispatch on blanket impls and inferred receivers ----

#[test]
fn blanket_trait_impl_method_on_primitive_is_typed() {
    no_errors(
        "trait Show { fn show(&self) -> i32; } impl<T> Show for T { fn show(&self) -> i32 { 1 } } fn main() { let x: i32 = 1; let _: i32 = x.show(); }",
    );
}

#[test]
fn generic_method_return_field_access_is_typed() {
    no_errors(
        "struct Inner { x: i32 } struct Outer<T> { v: T } impl<T> Outer<T> { fn get(&self) -> T { self.v } } fn main() { let o = Outer { v: Inner { x: 1 } }; let _: i32 = o.get().x; }",
    );
}

#[test]
fn blanket_trait_impl_method_on_reference_is_typed() {
    no_errors(
        "trait Show { fn show(&self) -> i32; } impl<T> Show for T { fn show(&self) -> i32 { 1 } } fn main() { let x: i32 = 1; let r: &i32 = &x; let _: i32 = r.show(); }",
    );
}

#[test]
fn generic_trait_method_turbofish_return_is_typed() {
    ok(
        "trait T { fn get<U>(&self, x: U) -> U; } struct S; impl T for S { fn get<U>(&self, x: U) -> U { x } } fn main() { let s = S; let _: bool = s.get::<bool>(true); }",
    );
}

// ---- for loops use exact IntoIterator resolution ----

#[test]
fn for_loop_over_array_typed_element() {
    no_errors("fn main() { let a = [1, 2, 3]; for x in a { let _: i32 = x; } }");
}

// ---- builtin method receiver shapes ----

#[test]
fn builtin_len_on_array_string_and_vec_refs() {
    ok(
        "fn f(s: &str) { let _: usize = s.len(); } fn g(v: &Vec<i32>) { let _: usize = v.len(); } fn h(a: &[i32; 2]) { let _: usize = a.len(); } fn main() {}",
    );
}

#[test]
fn builtin_len_on_slice_ref_and_string_ref() {
    ok(
        "fn f(s: &[i32]) { let _: usize = s.len(); } fn g(s: &String) { let _: usize = s.len(); } fn main() {}",
    );
}

// ---- method call arity and argument mismatch checks ----

#[test]
fn inherent_method_too_many_args_errors() {
    bad(
        "struct S; impl S { fn f(&self, x: i32) -> i32 { x } } fn main() { let s = S; let _ = s.f(1, 2); }",
        "this method takes",
    );
}

#[test]
fn inherent_method_bool_arg_for_i32_errors() {
    bad(
        "struct S; impl S { fn f(&self, x: i32) -> i32 { x } } fn main() { let s = S; let _ = s.f(true); }",
        "mismatched types",
    );
}

// ---- deferred let initialization and statement shapes ----

#[test]
fn deferred_let_with_annotation_is_typed() {
    ok("fn main() { let x: i32; x = 1; let _: i32 = x; }");
}

#[test]
fn deferred_let_without_annotation_is_pinned_by_assignment() {
    ok("fn main() { let x; x = 1; let _: i32 = x; }");
}

#[test]
fn deferred_let_mut_reassigned_is_typed() {
    ok("fn main() { let mut x: i32; x = 1; x = 2; let _: i32 = x; }");
}

#[test]
fn match_guard_with_nested_calls_is_typed() {
    ok(
        "fn g(x: i32) -> bool { x > 0 } fn main() { let x = 1; let _ = match x { y if g(y) => 1, _ => 0 }; }",
    );
}

#[test]
fn assignment_type_mismatch_errors() {
    bad(
        "fn main() { let mut x: i32 = 1; x = true; }",
        "mismatched types",
    );
}

#[test]
fn function_return_mismatch_errors() {
    bad("fn f() -> i32 { true } fn main() {}", "mismatched types");
}

#[test]
fn function_unit_body_allows_let_then_value() {
    ok("fn f() { let x = 1; let _ = x; } fn main() {}");
}

#[test]
fn ref_i32_to_string_uses_helper_when_defined() {
    ok(
        "fn i32_to_string(v: i32) -> String { String::new() } fn f(x: &i32) { let _: String = x.to_string(); } fn main() {}",
    );
}

// ---- lifetime scopes and module const type resolution ----

#[test]
fn fn_with_named_lifetime_is_typed() {
    ok("fn f<'a>(x: &'a i32) -> &'a i32 { x } fn main() {}");
}

#[test]
fn struct_with_named_lifetime_is_typed() {
    ok("struct S<'a> { x: &'a i32 } fn main() {}");
}

#[test]
fn impl_with_named_lifetime_is_typed() {
    ok(
        "struct S<'a> { x: &'a i32 } impl<'a> S<'a> { fn get(&self) -> &'a i32 { self.x } } fn main() {}",
    );
}

#[test]
fn trait_method_with_named_lifetime_is_typed() {
    ok("trait T<'a> { fn f(&self, x: &'a i32) -> &'a i32; } fn main() {}");
}

#[test]
fn module_const_with_bare_module_struct_type() {
    ok(
        "mod m { pub struct S { pub x: i32 } pub const C: S = S { x: 1 }; } fn main() { let _: i32 = m::C.x; }",
    );
}

#[test]
fn nested_module_const_with_bare_struct_type() {
    ok(
        "mod a { pub mod b { pub struct S { pub x: i32 } pub const C: S = S { x: 1 }; } } fn main() { let _: i32 = a::b::C.x; }",
    );
}

#[test]
fn for_loop_over_range_typed_element() {
    ok("fn main() { for i in 0..3 { let _: i32 = i; } }");
}

#[test]
fn for_loop_over_ref_vec_typed_element() {
    no_errors("fn main() { let v: Vec<i32> = Vec::new(); for x in &v { let _: &i32 = x; } }");
}
