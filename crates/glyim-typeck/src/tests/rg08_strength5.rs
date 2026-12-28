//! Fifth round of focused tests for surviving RG-08 mutants.

use glyim_diag::DiagSeverity;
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

fn typeck_debug(out: &CompileOutput) -> String {
    format!("{:?}", out.typeck_result.as_ref().expect("typeck result"))
}

// ---- string concatenation arms ----

const CONCAT_HELPER: &str = "fn __glyim_str_concat(a: String, b: &str) -> String { a }";

fn concat_src(body: &str) -> String {
    format!("{CONCAT_HELPER} fn main() {{ {body} }}")
}

#[test]
fn string_adt_plus_str_literal_uses_concat_helper() {
    let out = compile(&concat_src(
        "let s: String = String::from(\"a\") + \"b\"; let _ = s;",
    ));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(!typeck_debug(&out).contains("op: Add"));
}

#[test]
fn str_literal_plus_string_adt_uses_concat_helper() {
    let out = compile(&concat_src(
        "let b = String::from(\"b\"); let s: String = \"a\" + b; let _ = s;",
    ));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(!typeck_debug(&out).contains("op: Add"));
}

#[test]
fn str_plus_str_uses_concat_helper() {
    let out = compile(&concat_src(
        "let a: &str = \"a\"; let b: &str = \"b\"; let s: String = a + b; let _ = s;",
    ));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(!typeck_debug(&out).contains("op: Add"));
}

#[test]
fn string_plus_int_errors() {
    bad(
        &concat_src("let s = String::from(\"a\") + 1; let _ = s;"),
        "mismatched types",
    );
}

#[test]
fn int_plus_int_ok() {
    ok("fn main() { let _: i32 = 1 + 2; }");
}

// ---- logical operators ----

#[test]
fn and_requires_bool_lhs() {
    bad("fn main() { let _ = 1 && true; }", "mismatched types");
}

#[test]
fn or_requires_bool_rhs() {
    bad("fn main() { let _ = false || 1; }", "mismatched types");
}

// ---- for-loop item typing ----

#[test]
fn for_ref_slice_yields_ref_item() {
    ok("fn f(s: &[i32]) { for x in s { let _: &i32 = x; } } fn main() {}");
}

#[test]
fn for_slice_ref_yields_ref_item() {
    ok("fn main() { let a = [1, 2, 3]; let s: &[i32] = &a; for x in s { let _: &i32 = x; } }");
}

#[test]
fn for_array_yields_elem_item() {
    ok("fn main() { let a = [1, 2, 3]; for x in a { let _: i32 = x; } }");
}

// ---- match typing / exhaustiveness ----

#[test]
fn exhaustive_enum_match_ok() {
    ok("enum E { A, B } fn main() { let e = E::A; match e { E::A => {}, E::B => {} } }");
}

#[test]
fn match_missing_two_variants_listed() {
    bad(
        "enum E { A, B, C } fn main() { let e = E::A; match e { E::A => {} } }",
        "missing variants `B`, `C`",
    );
}

#[test]
fn match_result_pins_infer() {
    ok("fn main() { let x = match 1 { 0 => true, _ => false }; let _: bool = x; }");
}

// ---- trait path calls ----

#[test]
fn trait_path_call_two_segments_typed() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let s = S; let _: i32 = T::f(&s); }",
    );
}

#[test]
fn single_segment_function_call_typed() {
    ok("fn foo() -> i32 { 1 } fn main() { let _: i32 = foo(); }");
}

#[test]
fn nested_module_path_call_typed() {
    ok("mod a { pub mod b { pub fn f() -> i32 { 1 } } } fn main() { let _: i32 = a::b::f(); }");
}

#[test]
fn generic_param_assoc_call_typed() {
    ok("trait M { fn m(&self) -> i32; } fn f<T: M>(x: T) -> i32 { T::m(&x) } fn main() {}");
}

#[test]
fn trait_assoc_call_with_arg_typed() {
    ok(
        "trait B { fn b(x: i32) -> Self; } struct S; impl B for S { fn b(x: i32) -> S { S } } fn main() { let _: S = B::b(1); }",
    );
}

// ---- free function arity and argument typing ----

#[test]
fn generic_turbofish_wrong_arg_errors() {
    bad(
        "fn first<T>(x: T) {} fn main() { first::<i32>(true); }",
        "mismatched types",
    );
}

#[test]
fn generic_turbofish_return_typed() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let _: i32 = id::<i32>(1); }");
}

#[test]
fn generic_fn_infers_arg_and_return() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let _: i32 = id(1); }");
}

#[test]
fn fn_param_mismatch_errors() {
    bad("fn f(x: i32) {} fn main() { f(true); }", "mismatched types");
}

#[test]
fn fn_wrong_arity_errors() {
    bad("fn f(x: i32) {} fn main() { f(1, 2); }", "takes 1 argument");
}

// ---- method calls ----

#[test]
fn method_wrong_arg_errors() {
    bad(
        "struct S; impl S { fn f(&self, x: i32) {} } fn main() { let s = S; s.f(true); }",
        "mismatched types",
    );
}

#[test]
fn inherent_assoc_fn_call_typed() {
    ok("struct S; impl S { fn new() -> S { S } } fn main() { let _: S = S::new(); }");
}

#[test]
fn module_qualified_inherent_assoc_fn_typed() {
    ok(
        "mod m { pub struct S; impl S { fn new() -> S { S } } } fn main() { let _: m::S = m::S::new(); }",
    );
}

#[test]
fn generic_method_turbofish_typed() {
    ok(
        "struct S; impl S { fn id<T>(&self, x: T) -> T { x } } fn main() { let s = S; let _: bool = s.id::<bool>(true); }",
    );
}

#[test]
fn impl_and_method_generics_turbofish_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn id<U>(&self, x: U) -> U { x } } fn main() { let w: W<i32> = W { v: 1 }; let _: bool = w.id::<bool>(true); }",
    );
}

#[test]
fn generic_impl_method_returns_concrete_type() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn get(&self) -> T { self.v } } fn main() { let w: W<u64> = W { v: 1u64 }; let _: u64 = w.get(); }",
    );
}

#[test]
fn method_wrong_arity_errors() {
    bad(
        "struct S; impl S { fn f(&self, x: i32) {} } fn main() { let s = S; s.f(1, 2); }",
        "this method takes 2 argument",
    );
}

// ---- builtin method dispatch ----

#[test]
fn vec_push_wrong_arg_errors() {
    bad(
        "fn main() { let mut v: Vec<i32> = Vec::new(); v.push(true); }",
        "mismatched types",
    );
}

#[test]
fn vec_push_correct_arg_ok() {
    ok("fn main() { let mut v: Vec<i32> = Vec::new(); v.push(1); }");
}

#[test]
fn slice_len_method_typed() {
    ok("fn f(s: &[i32]) { let _: usize = s.len(); } fn main() {}");
}

#[test]
fn array_len_method_typed() {
    ok("fn main() { let a = [1, 2, 3]; let _ = a.len(); }");
}

// ---- fields, literals, indexing ----

#[test]
fn tuple_field_out_of_range_errors() {
    bad("fn main() { let t = (1, 2); let _ = t.2; }", "no field");
}

#[test]
fn struct_literal_wrong_field_type_errors() {
    bad(
        "struct S { x: i32 } fn main() { let _ = S { x: true }; }",
        "mismatched types",
    );
}

#[test]
fn enum_variant_wrong_field_type_errors() {
    bad(
        "enum E { A { x: i32 } } fn main() { let _ = E::A { x: true }; }",
        "mismatched types",
    );
}

#[test]
fn enum_variant_missing_field_errors() {
    bad(
        "enum E { A { x: i32, y: bool } } fn main() { let _ = E::A { x: 1 }; }",
        "missing field",
    );
}

#[test]
fn struct_literal_missing_field_errors() {
    bad(
        "struct S { x: i32, y: bool } fn main() { let _ = S { x: 1 }; }",
        "missing field",
    );
}

#[test]
fn vec_index_wrong_result_type_errors() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); let _: bool = v[0]; }",
        "mismatched types",
    );
}

#[test]
fn slice_index_typed() {
    ok("fn f(s: &[i32]) { let _: i32 = s[0]; } fn main() {}");
}

#[test]
fn non_indexable_integer_errors() {
    bad(
        "fn main() { let x = 1; let _ = x[0]; }",
        "indexing operation requires",
    );
}

// ---- closures and captures ----

#[test]
fn closure_expected_output_mismatch_errors() {
    bad(
        "fn main() { let f: fn(i32) -> bool = |x: i32| x; }",
        "mismatched types",
    );
}

#[test]
fn closure_expected_param_type_visible_in_body() {
    ok(
        "fn apply(f: fn(i32) -> i32, x: i32) -> i32 { f(x) } fn main() { let _ = apply(|x| { let _: i32 = x; x }, 1); }",
    );
}

#[test]
fn closure_expected_output_ok() {
    ok("fn main() { let f: fn() -> i32 = || 1; let _: i32 = f(); }");
}

#[test]
fn closure_capture_by_ref_mut_for_assignment() {
    let out = compile("fn main() { let mut c = 0; let f = || { c = 1; }; f(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("kind: ByRef(Mut)"));
}

#[test]
fn closure_capture_by_ref_not_for_read() {
    let out = compile("fn main() { let c = 0; let mut f = || { let _ = c; }; f(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("kind: ByRef(Not)"));
}

#[test]
fn closure_capture_by_value_for_move() {
    let out = compile("fn main() { let mut c = 0; let f = move || { c = 1; }; f(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("kind: ByValue"));
}

#[test]
fn closure_capture_mut_through_ref_mut_is_mutating() {
    let out = compile("fn main() { let mut c = 0; let mut f = || { let _ = &mut c; }; f(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("kind: ByRef(Mut)"));
}

#[test]
fn assignment_type_mismatch_errors() {
    bad(
        "fn main() { let mut x: bool = true; x = 1; }",
        "mismatched types",
    );
}

#[test]
fn return_type_mismatch_errors() {
    bad(
        "fn f() -> i32 { return true; } fn main() {}",
        "mismatched types",
    );
}

// ---- raw pointer methods produce the right comparison ----

#[test]
fn ptr_is_null_compiles_to_eq() {
    let out = compile("fn main() { let x: i32 = 1; let p: *const i32 = &x; let _ = p.is_null(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("op: Eq"));
}

#[test]
fn ptr_is_not_null_compiles_to_ne() {
    let out =
        compile("fn main() { let x: i32 = 1; let p: *const i32 = &x; let _ = p.is_not_null(); }");
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("op: Ne"));
}

// ---- lint attribute levels ----

#[test]
fn warn_attribute_overrides_deny_to_warning() {
    let out = compile(
        "#[deny(unsafe_fn_call)] #[warn(unsafe_fn_call)] fn main() { f(); } unsafe fn f() {}",
    );
    assert!(
        out.diagnostics
            .iter()
            .any(|d| matches!(d.severity, DiagSeverity::Warning)),
        "expected a warning, got {:?}",
        out.diagnostics
            .iter()
            .map(|d| (&d.message, d.severity))
            .collect::<Vec<_>>()
    );
}

// ---- item passes: forward references, trait defaults, extern ABI ----

#[test]
fn enum_forward_referenced_from_struct_field_ok() {
    ok("struct S { e: E } enum E { A } fn main() { let _ = S { e: E::A }; }");
}

#[test]
fn trait_default_method_resolves_self_call() {
    ok(r"
    trait T { fn a(&self) -> i32; fn b(&self) -> i32 { self.a() } }
    struct S;
    impl T for S { fn a(&self) -> i32 { 1 } }
    fn main() { let s = S; let _: i32 = s.b(); }");
}

#[test]
fn extern_c_adt_to_pointer_arg_errors() {
    bad(
        "extern \"C\" fn f(p: *const u8); fn main() { let s = String::from(\"x\"); f(s); }",
        "mismatched types",
    );
}

#[test]
fn extern_lowercase_c_adt_to_pointer_arg_errors() {
    bad(
        "extern \"c\" fn f(p: *const u8); fn main() { let s = String::from(\"x\"); f(s); }",
        "mismatched types",
    );
}

#[test]
fn const_single_segment_struct_type_resolves() {
    ok("struct S { x: i32 } const C: S = S { x: 1 }; fn main() { let _: i32 = C.x; }");
}

#[test]
fn static_single_segment_struct_type_resolves() {
    ok("struct S { x: i32 } static C: S = S { x: 1 }; fn main() { let _: i32 = C.x; }");
}

#[test]
fn try_operator_error_type_mismatch_errors() {
    bad(
        r"
        fn f() -> Result<i32, bool> {
            let r: Result<i32, u8> = Result::Ok(1);
            let v = r?;
            Result::Ok(v)
        }
        fn main() {}",
        "mismatched types",
    );
}

#[test]
fn generic_fn_closure_trait_object_ok() {
    ok(
        "fn apply<T, F: Fn(T) -> T>(x: T, f: F) -> T { f(x) } fn main() { let _: i32 = apply(1, |x| x); }",
    );
}

#[test]
fn method_on_blanket_impl_receiver_typed() {
    ok(
        "trait Tr { fn f(&self) -> i32; } impl<T> Tr for T { fn f(&self) -> i32 { 7 } } fn main() { let x = 5; let _: i32 = x.f(); }",
    );
}

// ---- additional targeted survivor cases ----

#[test]
fn for_mut_vec_ref_hint_diagnostic() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); for x in &mut v { let _ = x; } }",
        "is not iterable",
    );
}

#[test]
fn generic_enum_variant_constructor_pins_type() {
    ok("enum O<T> { S(T) } fn main() { let _: O<u64> = O::S(7u64); }");
}

#[test]
fn static_dispatch_tolerated_width_mismatch_ok() {
    ok(
        "struct S; impl S { fn f(&self, x: usize) -> usize { x } } fn main() { let s = S; let _: usize = s.f(1); }",
    );
}

#[test]
fn mut_ref_receiver_for_shared_method_ok() {
    ok(
        "struct S { x: i32 } impl S { fn get(&self) -> i32 { self.x } } fn f(s: &mut S) -> i32 { s.get() } fn main() {}",
    );
}

#[test]
fn field_access_through_box_deref_ok() {
    ok("struct S { x: i32 } fn main() { let b: Box<S> = Box::new(S { x: 1 }); let _: i32 = b.x; }");
}

#[test]
fn field_access_through_ref_ok() {
    ok("struct S { x: i32 } fn main() { let s = S { x: 1 }; let r = &s; let _: i32 = r.x; }");
}

#[test]
fn field_access_through_infer_unwrap_ok() {
    ok("struct S { x: i32 } fn main() { let s = Some(S { x: 1 }).unwrap(); let _: i32 = s.x; }");
}

#[test]
fn field_wrong_type_errors() {
    bad(
        "struct S { x: i32 } fn main() { let s = S { x: 1 }; let _: bool = s.x; }",
        "mismatched types",
    );
}

#[test]
fn generic_bound_field_method_call_ok() {
    ok(
        "trait Speak { fn speak(&self) -> i32; } struct F; impl Speak for F { fn speak(&self) -> i32 { 1 } } struct W<T> { f: T } fn call<T: Speak>(w: &W<T>) -> i32 { w.f.speak() } fn main() {}",
    );
}

#[test]
fn dyn_second_method_vtable_slot_typed() {
    let out = compile(
        "trait T { fn a(&self) -> i32; fn b(&self) -> i32; } struct S; impl T for S { fn a(&self) -> i32 { 1 } fn b(&self) -> i32 { 2 } } fn main() { let s = S; let d: &dyn T = &s; let _: i32 = d.b(); }",
    );
    assert!(out.diagnostics.is_empty());
    assert!(typeck_debug(&out).contains("dyn_method: Some(1)"));
}

#[test]
fn int_bitwise_and_comparison_ok() {
    ok(
        "fn main() { let _: i32 = 1 << 2; let _: bool = 1 < 2; let _: bool = true && false; let _: bool = true || false; }",
    );
}

#[test]
fn nested_if_else_types() {
    ok("fn f(x: i32) -> i32 { if x > 0 { x } else { -x } } fn main() {}");
}

#[test]
fn while_loop_condition_typed() {
    ok("fn main() { let mut x = 0; while false { x = 1; } let _ = x; }");
}

#[test]
fn if_condition_non_bool_errors() {
    bad("fn main() { if 1 {} }", "mismatched types");
}

#[test]
fn while_condition_non_bool_errors() {
    bad("fn main() { while 1 {} }", "mismatched types");
}

#[test]
fn generic_iterator_param_for_loop_ok() {
    ok(
        "trait Iterator { type Item; fn next(&mut self) -> Self::Item; } fn f<I: Iterator>(i: I) { for x in i { let _ = x; } } fn main() {}",
    );
}

#[test]
fn match_pattern_type_mismatch_errors() {
    bad(
        "fn main() { match 1 { true => {}, _ => {} } }",
        "mismatched types",
    );
}

#[test]
fn invalid_cast_errors() {
    bad("fn main() { let _ = 1 as bool; }", "invalid cast");
}

#[test]
fn let_annotation_mismatch_errors() {
    bad("fn main() { let x: i32 = true; }", "mismatched types");
}

#[test]
fn add_type_mismatch_errors() {
    bad("fn main() { let _ = 1 + true; }", "mismatched types");
}

#[test]
fn ref_annotation_mismatch_errors() {
    bad("fn main() { let x: &i32 = true; }", "mismatched types");
}

#[test]
fn for_owned_vec_hint_mentions_into_iter() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); for x in v { let _ = x; } }",
        "into_iter",
    );
}

#[test]
fn variant_pattern_on_error_scrutinee_does_not_report_variant_error() {
    let out =
        compile("fn main() { let x = no_such_fn(); match x { Option::Some(_) => {}, _ => {} } }");
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.message.contains("pattern is a variant of")),
        "unexpected pattern/scrutinee diagnostic: {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn or_pattern_nested_bindings_consistent() {
    ok("fn main() { match (1, 2) { (a, _) | (_, a) => { let _ = a; } } }");
}

#[test]
fn match_missing_variant_shapes_are_distinct() {
    let out = compile(
        "enum E { A, B(i32), C { x: i32 } } fn main() { let e = E::A; match e { E::A => {} } }",
    );
    assert_diag_contains(&out.diagnostics, "missing variants `B`, `C`");
    let structured = format!("{:?}", out.diagnostics[0].structured);
    assert!(structured.contains("Tuple(1)"), "{structured}");
    assert!(structured.contains("x"), "{structured}");
}

#[test]
fn single_segment_call_named_like_trait_is_not_trait_call() {
    ok("trait T { fn f(&self); } fn T() -> i32 { 1 } fn main() { let _: i32 = T(); }");
}

#[test]
fn dyn_method_wrong_arg_errors() {
    bad(
        "trait T { fn f(&self, x: i32) -> i32; } struct S; impl T for S { fn f(&self, x: i32) -> i32 { x } } fn main() { let s = S; let d: &dyn T = &s; let _ = d.f(true); }",
        "mismatched types",
    );
}

#[test]
fn value_receiver_for_ref_self_method_autorefs() {
    let out = compile(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn call(s: S) -> i32 { s.f() } fn main() {}",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(
        typeck_debug(&out).contains("kind: Ref {"),
        "expected an autoref wrapper in THIR"
    );
}

#[test]
fn shared_ref_receiver_is_passed_through() {
    let out = compile(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn call(s: &S) -> i32 { s.f() } fn main() {}",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(!typeck_debug(&out).contains("kind: Ref {"));
}

#[test]
fn mut_ref_receiver_is_coerced_to_shared_ref_passthrough() {
    let out = compile(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn call(s: &mut S) -> i32 { s.f() } fn main() {}",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(!typeck_debug(&out).contains("kind: Ref {"));
}

#[test]
fn generic_bound_field_receiver_autorefs() {
    let out = compile(
        "trait T { fn f(&mut self); } struct F; impl T for F { fn f(&mut self) {} } struct W<X> { f: X } fn call<X: T>(w: &mut W<X>) { w.f.f(); } fn main() {}",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert!(
        typeck_debug(&out).contains("kind: Ref {"),
        "expected a mut autoref for a trait-bound field receiver"
    );
}

#[test]
fn method_closure_arg_gets_expected_param_type() {
    ok(
        "struct S; impl S { fn run(&self, f: fn(i32) -> i32) -> i32 { f(1) } } fn main() { let s = S; let _: i32 = s.run(|x| { let _: i32 = x; x }); }",
    );
}

#[test]
fn array_equality_ok() {
    ok("fn main() { let a = [1, 2]; let b = [3, 4]; let _ = a == b; }");
}

#[test]
fn slice_ref_equality_slice_rejected() {
    bad(
        "fn f(s: &[i32]) { let _ = s == s; } fn main() {}",
        "comparison operator not defined for `&[i32]`",
    );
}

#[test]
fn tuple_equality_ok() {
    ok("fn main() { let a = (1, 2); let b = (1, 2); let _ = a == b; }");
}

#[test]
fn method_closure_arg_wrong_return_errors() {
    bad(
        "struct S; impl S { fn run(&self, f: fn(i32) -> i32) -> i32 { f(1) } } fn main() { let s = S; let _ = s.run(|x| true); }",
        "mismatched types",
    );
}
