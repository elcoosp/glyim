//! Focused tests for surviving mutants found in the RG-08 mutation run.
//! Each test compiles one small program through the real pipeline and pins
//! the observable outcome (clean build or a specific diagnostic).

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

// ---- raw-pointer arithmetic methods ----

#[test]
fn ptr_is_null_is_typed() {
    ok("fn main() { let x: i32 = 1; let p: *const i32 = &x; let _ = p.is_null(); }");
}

#[test]
fn ptr_is_not_null_is_typed() {
    ok("fn main() { let x: i32 = 1; let p: *const i32 = &x; let _ = p.is_not_null(); }");
}

#[test]
fn ptr_addr_is_typed() {
    ok("fn main() { let x: i32 = 1; let p: *const i32 = &x; let _ = p.addr(); }");
}

// ---- comparison and bitwise operand rules ----

#[test]
fn adt_equality_reports_unsupported_comparison() {
    bad(
        "struct P { x: i32 } fn main() { let a = P { x: 1 }; let b = P { x: 2 }; let _ = a == b; }",
        "comparison operator not defined",
    );
}

#[test]
fn bitwise_and_on_bool_errors() {
    bad(
        "fn main() { let _ = true & false; }",
        "bitwise operators require integer operands",
    );
}

#[test]
fn bitwise_or_on_bool_errors() {
    bad(
        "fn main() { let _ = true | false; }",
        "bitwise operators require integer operands",
    );
}

#[test]
fn logical_and_on_integer_errors() {
    bad("fn main() { let _ = true && 1; }", "mismatched types");
}

// ---- string concatenation desugar ----

#[test]
fn string_plus_int_errors() {
    bad(
        "fn main() { let a = String::from(\"a\"); let _ = a + 1; }",
        "mismatched types",
    );
}

#[test]
fn int_plus_string_errors() {
    bad("fn main() { let _ = 1 + \"b\"; }", "mismatched types");
}

#[test]
fn string_plus_plain_str_literal_compiles() {
    ok("fn main() { let s = String::from(\"a\"); let t = s + \"b\"; let _ = t; }");
}

#[test]
fn string_plus_string_compiles() {
    ok(
        "fn main() { let a = String::from(\"a\"); let b = String::from(\"b\"); let c = a + b; let _ = c; }",
    );
}

#[test]
fn str_ref_plus_str_ref_compiles() {
    ok("fn f(x: &str, y: &str) { let _ = x + y; } fn main() {}");
}

#[test]
fn string_param_plus_str_param_errors() {
    bad(
        "fn f(x: String, y: &str) { let _ = x + y; } fn main() {}",
        "mismatched types",
    );
}

// ---- for-loop iterable classification ----

#[test]
fn for_over_slice_ref_compiles() {
    ok("fn f(s: &[i32]) { for x in s { let _ = x; } } fn main() {}");
}

#[test]
fn for_over_mut_slice_compiles() {
    ok("fn f(s: &mut [i32]) { for x in s { let _ = x; } } fn main() {}");
}

#[test]
fn for_over_shared_vec_ref_compiles() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); for x in &v { let _ = x; } }");
}

#[test]
fn for_over_mut_vec_ref_errors() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); for x in &mut v { let _ = x; } }",
        "is not iterable",
    );
}

#[test]
fn for_over_integer_errors() {
    bad("fn main() { for x in 5 { let _ = x; } }", "is not iterable");
}

#[test]
fn for_over_inclusive_range_compiles() {
    ok("fn main() { for i in 0..=3 { let _ = i; } }");
}

#[test]
fn for_over_array_compiles() {
    ok("fn main() { let v = [1, 2, 3]; for x in v { let _ = x; } }");
}

// ---- exhaustiveness with binding / tuple patterns ----

#[test]
fn match_enum_binding_missing_variant_is_reported() {
    bad(
        "enum E { A(i32), B } fn main() { let e = E::A(1); match e { E::A(x) => { let _ = x; } } }",
        "non-exhaustive match: missing variants `B`",
    );
}

#[test]
fn match_enum_at_binding_covers_variant() {
    ok(
        "enum E { A(i32), B } fn main() { let e = E::A(1); match e { x @ E::A(_) => { let _ = x; }, E::B => {} } }",
    );
}

#[test]
fn match_enum_tuple_pattern_covers_variant() {
    ok(
        "enum E { A(i32, i32), B } fn main() { let e = E::A(1, 2); match e { E::A(a, b) => { let _ = (a, b); }, E::B => {} } }",
    );
}

// ---- trait / impl resolution ----

#[test]
fn trait_impl_for_reference_compiles() {
    ok(
        "trait T { fn get(self) -> i32; } impl T for &i32 { fn get(self) -> i32 { *self } } fn f(x: &i32) { let _ = x.get(); } fn main() {}",
    );
}

#[test]
fn qualified_trait_method_call_compiles() {
    ok(
        "trait Tr { fn get(&self) -> i32; } struct S { x: i32 } impl Tr for S { fn get(&self) -> i32 { self.x } } fn main() { let s = S { x: 1 }; let _ = Tr::get(&s); }",
    );
}

#[test]
fn impl_in_module_method_call_compiles() {
    ok(
        "mod m { pub struct S { pub x: i32 } impl S { fn get(&self) -> i32 { self.x } } } fn main() { let s = m::S { x: 1 }; let _ = s.get(); }",
    );
}

#[test]
fn impl_method_defined_after_caller_compiles() {
    ok(
        "fn main() { let s = S { x: 1 }; let _ = s.get(); } struct S { x: i32 } impl S { fn get(&self) -> i32 { self.x } }",
    );
}

#[test]
fn trait_method_impl_after_trait_compiles() {
    ok(
        "trait Tr { fn f(&self) -> i32; } struct S; impl Tr for S { fn f(&self) -> i32 { 1 } } fn g(x: &S) -> i32 { x.f() } fn main() {}",
    );
}

// ---- modules, consts, statics ----

#[test]
fn const_in_module_visible_through_path() {
    ok("mod m { pub const X: i32 = 5; } fn main() { let _ = m::X; }");
}

#[test]
fn const_used_before_declaration() {
    ok("fn main() { let _ = X; } const X: i32 = 5;");
}

#[test]
fn static_value_visible() {
    ok("static S: i32 = 3; fn main() { let _ = S; }");
}

#[test]
fn static_in_module_visible_through_path() {
    ok("mod m { pub static S: i32 = 3; } fn main() { let _ = m::S; }");
}

#[test]
fn mutable_static_visible() {
    ok("static mut S: i32 = 3; fn main() { let _ = S; }");
}

#[test]
fn nested_module_fn_call_compiles() {
    ok("mod a { pub mod b { pub fn f() -> i32 { 1 } } } fn main() { let _ = a::b::f(); }");
}

#[test]
fn module_fn_call_compiles() {
    ok("mod m { pub fn f() -> i32 { 1 } } fn main() { let _ = m::f(); }");
}

// ---- nested functions ----

#[test]
fn nested_function_call_compiles() {
    ok("fn main() { fn inner() -> i32 { 1 } let _ = inner(); }");
}

#[test]
fn nested_function_forward_call_compiles() {
    ok("fn main() { fn outer() -> i32 { inner() } fn inner() -> i32 { 2 } let _ = outer(); }");
}

// ---- ADT registration passes ----

#[test]
fn forward_referenced_generic_struct_compiles() {
    ok("struct A<T> { b: B<T> } struct B<T> { x: T } fn main() { let _ = A { b: B { x: 1 } }; }");
}

#[test]
fn generic_struct_bound_assoc_type_field_compiles() {
    ok("trait It { type Item; } struct Map<I: It> { x: I::Item } fn main() {}");
}

#[test]
fn generic_enum_bound_assoc_type_field_compiles() {
    ok("trait It { type Item; } enum E<I: It> { A(I::Item), B } fn main() {}");
}

#[test]
fn trait_in_module_compiles() {
    ok("mod m { pub trait T { fn get(&self) -> i32; } } fn main() {}");
}

// ---- call arity and callee shapes ----

#[test]
fn wrong_function_arity_is_reported() {
    bad(
        "fn f(a: i32) -> i32 { a } fn main() { let _ = f(1, 2); }",
        "this function takes 1 argument(s) but 2 were supplied",
    );
}

#[test]
fn fn_pointer_call_compiles() {
    ok(
        "fn add(a: i32, b: i32) -> i32 { a + b } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(1, 2); }",
    );
}

#[test]
fn fn_pointer_wrong_arity_is_reported() {
    bad(
        "fn add(a: i32, b: i32) -> i32 { a + b } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(1); }",
        "function pointer expects 2 arguments, got 1",
    );
}

#[test]
fn fn_pointer_wrong_argument_type_is_reported() {
    bad(
        "fn add(a: i32, b: i32) -> i32 { a + b } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(true, 2); }",
        "mismatched types",
    );
}

// ---- if / unary ----

#[test]
fn if_branch_type_mismatch_is_reported() {
    bad(
        "fn main() { let _ = if true { 1 } else { true }; }",
        "mismatched types",
    );
}

#[test]
fn if_without_else_used_as_integer_is_reported() {
    bad(
        "fn main() { let x = if true { 1 }; let _ = x; }",
        "mismatched types",
    );
}

#[test]
fn unary_negation_of_bool_is_reported() {
    bad(
        "fn main() { let _ = -true; }",
        "cannot apply unary negation to non-numeric type",
    );
}

#[test]
fn mutable_ref_to_captured_local_compiles() {
    ok("fn main() { let mut x = 1; let mut f = move || { x = 2; }; f(); }");
}

// ---- method calls ----

#[test]
fn method_arity_mismatch_is_reported() {
    bad(
        "struct S; impl S { fn f(&self, a: i32) -> i32 { a } } fn main() { let s = S; let _ = s.f(1, 2); }",
        "this method takes 2 arguments but 3 were supplied",
    );
}

#[test]
fn method_wrong_argument_type_is_reported() {
    bad(
        "struct S; impl S { fn f(&self, a: i32) -> i32 { a } } fn main() { let s = S; let _ = s.f(true); }",
        "mismatched types",
    );
}

#[test]
fn generic_impl_method_compiles() {
    ok(
        "struct Box2<T> { v: T } impl<T> Box2<T> { fn get(&self) -> T { self.v } } fn main() { let b = Box2 { v: 1 }; let x: i32 = b.get(); let _ = x; }",
    );
}

#[test]
fn method_on_mut_receiver_compiles() {
    ok(
        "struct S { x: i32 } impl S { fn bump(&mut self) { self.x = self.x + 1; } } fn main() { let mut s = S { x: 1 }; s.bump(); }",
    );
}

#[test]
fn method_on_reference_receiver_compiles() {
    ok(
        "struct S { x: i32 } impl S { fn get(&self) -> i32 { self.x } } fn f(s: &S) -> i32 { s.get() } fn main() {}",
    );
}

// ---- closures and fn-trait bounds ----

#[test]
fn closure_call_compiles() {
    ok("fn main() { let f = |x: i32| x + 1; let _ = f(2); }");
}

#[test]
fn closure_captures_local_compiles() {
    ok("fn main() { let y = 10; let f = |x: i32| x + y; let _ = f(2); }");
}

#[test]
fn fn_trait_bound_call_compiles() {
    ok("fn call<F: Fn(i32) -> i32>(f: F) -> i32 { f(1) } fn main() { let _ = call(|x| x + 1); }");
}

#[test]
fn closure_wrong_arity_is_reported() {
    bad(
        "fn main() { let f = |x: i32| x + 1; let _ = f(1, 2); }",
        "closure expects 1 arguments, got 2",
    );
}

// ---- explicit generic and expected-type propagation ----

#[test]
fn turbofish_call_compiles() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let x: i32 = id::<i32>(1); let _ = x; }");
}

#[test]
fn generic_return_only_param_pinned_by_annotation() {
    ok(
        "fn make<T>() -> Option<T> { Option::None } fn main() { let o: Option<i32> = make(); let _ = o; }",
    );
}

#[test]
fn generic_argument_wrong_type_is_reported() {
    bad(
        "fn id<T>(x: T) -> T { x } fn main() { let x: i32 = id::<i32>(true); let _ = x; }",
        "mismatched types",
    );
}

#[test]
fn result_value_constructor_pins_formal_inference() {
    ok("fn f(r: Result<i32, i32>) { let _ = r; } fn main() { f(Result::Ok(0)); }");
}

// ---- generic trait associated function through a param bound ----

#[test]
fn param_bound_associated_function_call_compiles() {
    ok(
        "trait FromStr2 { fn from_str2(s: &str) -> Self; } fn parse<T: FromStr2>(s: &str) -> T { T::from_str2(s) } fn main() {}",
    );
}

#[test]
fn trait_associated_default_uses_expected_type() {
    ok(
        "trait Def { fn make() -> Self; } impl Def for i32 { fn make() -> i32 { 0 } } fn main() { let x: i32 = Def::make(); let _ = x; }",
    );
}
