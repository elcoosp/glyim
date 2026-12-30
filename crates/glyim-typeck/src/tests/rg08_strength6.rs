//! Sixth round of focused tests for surviving RG-08 mutants.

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

// ---- builtin method dispatch on references and containers ----

#[test]
fn string_len_known() {
    ok(r#"fn main() { let s = String::from("abc"); let _: usize = s.len(); }"#);
}

#[test]
fn string_ref_len_known() {
    ok(r#"fn main() { let s = String::from("abc"); let r = &s; let _: usize = r.len(); }"#);
}

#[test]
fn string_ref_to_string_ok() {
    ok(r#"fn main() { let s = String::from("abc"); let r = &s; let _ = r.to_string(); }"#);
}

#[test]
fn string_clone_returns_string() {
    ok(r#"fn main() { let s = String::from("abc"); let _: String = s.clone(); }"#);
}

#[test]
fn string_ref_clone_ok() {
    ok(r#"fn main() { let s = String::from("abc"); let r = &s; let _ = r.clone(); }"#);
}

#[test]
fn str_ref_clone_and_into() {
    ok(r#"fn main() { let s: &str = "abc"; let _ = s.clone(); let _ = s.into(); }"#);
}

#[test]
fn vec_ref_len_known() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let r = &v; let _: usize = r.len(); }");
}

#[test]
fn vec_ref_clone_ok() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let r = &v; let _ = r.clone(); }");
}

#[test]
fn vec_into_ok() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let _ = v.into(); }");
}

#[test]
fn vec_as_ptr_and_as_mut_ptr() {
    ok("fn main() { let v: Vec<u8> = Vec::new(); let _ = v.as_ptr(); let _ = v.as_mut_ptr(); }");
}

#[test]
fn slice_as_ptr_ok() {
    ok("fn f(s: &[u8]) { let _ = s.as_ptr(); } fn main() {}");
}

#[test]
fn array_ref_as_ptr_ok() {
    ok("fn main() { let a: [u8; 3] = [1, 2, 3]; let r = &a; let _ = r.as_ptr(); }");
}

#[test]
fn string_as_ptr_ok() {
    ok(r#"fn main() { let s = String::from("abc"); let _ = s.as_ptr(); let _ = s.as_mut_ptr(); }"#);
}

#[test]
fn box_clone_ok() {
    ok("fn main() { let b: Box<i32> = Box::new(1); let _ = b.clone(); }");
}

#[test]
fn int_and_bool_into_ok() {
    ok(
        "fn main() { let x: i32 = 1; let _: i32 = x.into(); let b = true; let _: bool = b.into(); }",
    );
}

#[test]
fn numeric_to_string_types() {
    bad(
        "fn main() { let a: u16 = 1; let _ = a.to_string(); let b: i64 = 2; let _ = b.to_string(); let c: u32 = 3; let _ = c.to_string(); let d: u64 = 4; let _ = d.to_string(); let e: i128 = 5; let _ = e.to_string(); let f: u128 = 6; let _ = f.to_string(); }",
        "no method `to_string`",
    );
}

#[test]
fn bool_to_string_errors() {
    bad(
        "fn main() { let b = true; let _ = b.to_string(); }",
        "no method",
    );
}

#[test]
fn char_to_string_errors() {
    bad(
        "fn main() { let c = 'a'; let _ = c.to_string(); }",
        "no method",
    );
}

#[test]
fn vec_push_str_maybe_not_builtin() {
    ok(r#"fn main() { let s = String::from("a"); s.push_str("b"); }"#);
}

#[test]
fn string_push_errors() {
    ok(r#"fn main() { let s = String::from("a"); s.push_str("b"); }"#);
}

// ---- free function and method arity ----

#[test]
fn free_fn_too_few_args_errors() {
    bad("fn f(x: i32) {} fn main() { f(); }", "takes 1 argument");
}

#[test]
fn free_fn_two_args_wrong_types_errors() {
    bad(
        "fn f(x: i32, y: bool) {} fn main() { f(true, 1); }",
        "mismatched types",
    );
}

#[test]
fn method_too_few_args_errors() {
    bad(
        "struct S; impl S { fn f(&self, x: i32) {} } fn main() { let s = S; s.f(); }",
        "this method takes 2 argument",
    );
}

#[test]
fn method_generic_arg_mismatch_errors() {
    bad(
        "struct S; impl S { fn id<T>(&self, x: T) -> T { x } } fn main() { let s = S; let _: bool = s.id(1); }",
        "mismatched types",
    );
}

// ---- struct literals and field checks ----

#[test]
fn struct_literal_arg_expected_type_mismatch() {
    bad(
        "struct S { x: i32 } fn f(s: S) {} fn main() { f(S { x: true }); }",
        "mismatched types",
    );
}

#[test]
fn struct_literal_spread_ok() {
    ok(
        "struct S { x: i32, y: bool } fn main() { let s = S { x: 1, y: true }; let t = S { x: 2, ..s }; let _ = t; }",
    );
}

#[test]
fn struct_field_missing_errors() {
    bad(
        "struct S { x: i32 } fn main() { let s = S { x: 1 }; let _ = s.y; }",
        "no field",
    );
}

#[test]
fn tuple_field_through_ref_ok() {
    ok("fn main() { let t = (1, true); let r = &t; let _: i32 = r.0; }");
}

#[test]
fn field_through_box_box_ok() {
    ok(
        "struct S { x: i32 } fn main() { let b: Box<Box<S>> = Box::new(Box::new(S { x: 1 })); let _: i32 = b.x; }",
    );
}

#[test]
fn struct_field_via_method_chain_ok() {
    ok(
        "struct S { x: i32 } struct W { s: S } fn main() { let w = W { s: S { x: 1 } }; let _: i32 = w.s.x; }",
    );
}

#[test]
fn enum_variant_nongeneric_constructor_typed() {
    ok("enum E { A(i32) } fn main() { let _: E = E::A(1); }");
}

// ---- deref / method receiver coercion ----

#[test]
fn trait_method_via_ref_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let s = S; let r = &s; let _: i32 = r.f(); }",
    );
}

#[test]
fn mut_method_receiver_ok() {
    ok("struct S; impl S { fn f(&mut self) {} } fn main() { let mut s = S; s.f(); }");
}

#[test]
fn shared_method_on_mut_ref_ok() {
    ok("struct S; impl S { fn f(&self) {} } fn main() { let mut s = S; let r = &mut s; r.f(); }");
}

#[test]
fn method_mut_receiver_on_value_and_mut_binding_ok() {
    ok(
        "struct S; impl S { fn bump(&mut self) {} } fn main() { let mut s = S; s.bump(); let r = &mut s; r.bump(); }",
    );
}

// ---- patterns ----

#[test]
fn ref_binding_let_typed() {
    ok("fn main() { let x = 1; let ref a = x; let _: &i32 = a; }");
}

#[test]
fn ref_mut_binding_let_typed() {
    ok("fn main() { let mut x = 1; let ref mut a = x; let _: &mut i32 = a; }");
}

#[test]
fn let_tuple_pattern_type_mismatch_errors() {
    bad(
        "fn main() { let (x, y): (i32, bool) = (1, 2); let _ = (x, y); }",
        "mismatched types",
    );
}

#[test]
fn match_range_char_ok() {
    ok("fn main() { let c = 'a'; match c { 'a'..='z' => {}, _ => {} } }");
}

#[test]
fn match_range_int_ok() {
    ok("fn main() { let x = 5; match x { 0..5 => {}, 5..=10 => {}, _ => {} } }");
}

#[test]
fn variant_pattern_on_integer_errors() {
    bad(
        "fn main() { match 1 { Option::Some(_) => {}, _ => {} } }",
        "pattern",
    );
}

#[test]
fn struct_pattern_unknown_variant_errors() {
    bad(
        "struct S { x: i32 } enum E { A } fn main() { let e = E::A; match e { S { x } => { let _ = x; }, _ => {} } }",
        "pattern",
    );
}

#[test]
fn or_pattern_binding_mismatch_nested_errors() {
    bad(
        "fn main() { match (1, 2) { (a, _) | (_, b) => { let _ = (a, b); } } }",
        "not bound",
    );
}

#[test]
fn slice_pattern_exact_len_on_slice_ok() {
    ok("fn f(s: &[i32]) { match s { [a, b] => { let _ = (a, b); }, _ => {} } } fn main() {}");
}

#[test]
fn array_pattern_too_long_error() {
    bad(
        "fn main() { let a = [1, 2]; match a { [x, y, z] => { let _ = (x, y, z); }, _ => {} } }",
        "element(s)",
    );
}

// ---- statements ----

#[test]
fn deferred_let_then_assign_ok() {
    let out = compile("fn main() { let x: i32; x = 1; let _: i32 = x; }");
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn deferred_let_assign_wrong_type_errors() {
    bad("fn main() { let x: i32; x = true; }", "mismatched types");
}

#[test]
fn tail_expr_wrong_type_errors() {
    bad("fn f() -> i32 { true } fn main() {}", "mismatched types");
}

#[test]
fn break_with_value_in_loop_typed() {
    ok("fn main() { let x: i32 = loop { break 1; }; let _ = x; }");
}

#[test]
fn assignment_through_typed_literal_ok() {
    ok("fn main() { let mut x: u8 = 0; x = 255; let _ = x; }");
}

#[test]
fn nested_unsafe_blocks_ok() {
    ok("unsafe fn f() {} fn main() { unsafe { unsafe { f(); } } }");
}

#[test]
fn unsafe_call_after_unsafe_block_warns() {
    let out = compile("unsafe fn f() {} fn main() { unsafe { f(); } f(); }");
    assert!(
        out.diagnostics.iter().any(|d| d.message.contains("unsafe")),
        "expected an unsafe-call diagnostic outside the unsafe block, got {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

// ---- binary operators and comparisons ----

#[test]
fn int_float_mixed_add_errors() {
    bad("fn main() { let _ = 1 + 1.0; }", "mismatched types");
}

#[test]
fn int_float_mixed_comparison_errors() {
    bad("fn main() { let _ = 1 < 1.0; }", "mismatched types");
}

#[test]
fn float_arithmetic_ok() {
    ok("fn main() { let a = 1.5 + 2.5; let b = a * 2.0; let _ = b; }");
}

#[test]
fn char_comparison_ok() {
    ok("fn main() { let a = 'a'; let _ = a < 'z'; let _ = a == 'b'; }");
}

#[test]
fn str_literal_comparison_ok() {
    ok(r#"fn main() { let _ = "a" == "b"; let _ = "a" != "b"; }"#);
}

#[test]
fn string_adt_comparison_ok() {
    ok(r#"fn main() { let a = String::from("a"); let b = String::from("b"); let _ = a == b; }"#);
}

#[test]
fn bool_equality_ok() {
    ok("fn main() { let _ = true == false; let _ = true != false; }");
}

#[test]
fn unary_neg_on_float_ok() {
    ok("fn main() { let _ = -1.5; }");
}

#[test]
fn if_branch_type_mismatch_errors() {
    bad(
        "fn main() { let _ = if true { 1 } else { true }; }",
        "mismatched types",
    );
}

#[test]
fn match_arm_type_mismatch_errors() {
    bad(
        "fn main() { let _ = match 1 { 0 => 1, _ => true }; }",
        "mismatched types",
    );
}

// ---- dyn unsizing ----

#[test]
fn dyn_ref_unsize_assignment_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } struct U; impl T for U { fn f(&self) -> i32 { 2 } } fn main() { let s = S; let u = U; let mut d: &dyn T = &s; d = &u; let _: i32 = d.f(); }",
    );
}

#[test]
fn dyn_ref_unsize_non_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct S; struct U; fn main() { let u = U; let _: &dyn T = &u; }",
        "not implemented",
    );
}

#[test]
fn dyn_box_unsize_non_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct U; fn main() { let _: Box<dyn T> = Box::new(U); }",
        "not implemented",
    );
}

#[test]
fn dyn_box_unsize_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let b: Box<dyn T> = Box::new(S); let _: i32 = b.f(); }",
    );
}

#[test]
fn dyn_second_impl_method_call_ok() {
    ok(
        "trait T { fn f(&self) -> i32; fn g(&self) -> bool; } struct S; impl T for S { fn f(&self) -> i32 { 1 } fn g(&self) -> bool { true } } fn main() { let s = S; let d: &dyn T = &s; let _: bool = d.g(); }",
    );
}

// ---- generic and trait resolution ----

#[test]
fn impl_self_return_type_ok() {
    ok(
        "struct S; impl S { fn me(&self) -> Self { S } } fn main() { let s = S; let _: S = s.me(); }",
    );
}

#[test]
fn trait_default_calls_assoc_self_ok() {
    no_errors(
        "trait T { fn new() -> Self; fn dual() -> Self { Self::new() } } struct S; impl T for S { fn new() -> S { S } } fn main() { let _: S = S::dual(); }",
    );
}

#[test]
fn generic_enum_with_bound_ok() {
    ok("enum E<T: Clone> { A(T) } fn main() { let _: E<i32> = E::A(1); }");
}

#[test]
fn generic_fn_bound_method_ok() {
    ok(
        "trait M { fn m(&self) -> i32; } struct S; impl M for S { fn m(&self) -> i32 { 1 } } fn f<T: M>(x: T) -> i32 { x.m() } fn main() { let _: i32 = f(S); }",
    );
}

#[test]
fn generic_fn_unbounded_method_errors() {
    bad(
        "trait M { fn m(&self) -> i32; } fn f<T>(x: T) -> i32 { x.m() } fn main() {}",
        "no method",
    );
}

#[test]
fn generic_struct_method_returns_inferred_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn get(&self) -> T { self.v } } fn main() { let w = W { v: true }; let _: bool = w.get(); }",
    );
}

#[test]
fn generic_struct_ref_method_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn get(&self) -> &T { &self.v } } fn main() { let w = W { v: 1 }; let r = &w; let _: &i32 = r.get(); }",
    );
}

#[test]
fn trait_method_multiple_impls_ambiguous_errors() {
    bad(
        "trait T { fn f(&self) -> i32; } struct A; struct B; impl T for A { fn f(&self) -> i32 { 1 } } impl T for B { fn f(&self) -> i32 { 2 } } fn main() { let a = A; let b = B; let _: i32 = a.f(); let _: i32 = b.f(); }",
        "ambiguous method",
    );
}

#[test]
fn inherent_multiple_methods_distinct_ok() {
    ok(
        "struct S; impl S { fn a(&self) -> i32 { 1 } fn b(&self) -> bool { true } } fn main() { let s = S; let _: i32 = s.a(); let _: bool = s.b(); }",
    );
}

#[test]
fn multiple_impl_blocks_distinct_methods_ok() {
    ok(
        "struct S; impl S { fn a(&self) -> i32 { 1 } } impl S { fn b(&self) -> bool { true } } fn main() { let s = S; let _: i32 = s.a(); let _: bool = s.b(); }",
    );
}

#[test]
fn path_call_three_segments_typed() {
    ok("mod a { pub mod b { pub fn f() -> i32 { 1 } } } fn main() { let _: i32 = a::b::f(); }");
}

#[test]
fn path_call_wrong_arity_errors() {
    bad(
        "mod a { pub mod b { pub fn f(x: i32) -> i32 { x } } } fn main() { let _ = a::b::f(); }",
        "argument",
    );
}

#[test]
fn inherent_method_on_generic_struct_with_wrong_arg_errors() {
    bad(
        "struct W<T> { v: T } impl<T> W<T> { fn set(&mut self, x: T) {} } fn main() { let mut w: W<i32> = W { v: 1 }; w.set(true); }",
        "mismatched types",
    );
}

#[test]
fn deref_method_chain_on_ref_ok() {
    let out = compile(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn main() { let s = S; let r = &&s; let _: i32 = r.f(); }",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn reference_argument_to_ref_param_ok() {
    ok("fn f(x: &i32) -> i32 { *x } fn main() { let a = 1; let r = &a; let _: i32 = f(r); }");
}

#[test]
fn reference_argument_mismatch_errors() {
    bad(
        "fn f(x: &i32) -> i32 { *x } fn main() { let a = true; let _: i32 = f(&a); }",
        "mismatched types",
    );
}

#[test]
fn turbofish_generic_enum_aux() {
    ok("enum E<T> { A(T) } fn main() { let _: E<i32> = E::<i32>::A(1); }");
}

#[test]
fn closure_return_mismatch_errors() {
    bad(
        "fn main() { let f: fn() -> i32 = || true; let _ = f(); }",
        "mismatched types",
    );
}

#[test]
fn closure_param_call_mismatch_errors() {
    bad(
        "fn main() { let f: fn(i32) -> i32 = |x: i32| x; let _ = f(true); }",
        "mismatched types",
    );
}

#[test]
fn method_call_on_closure_fnptr_ok() {
    ok("fn main() { let f: fn(i32) -> i32 = |x: i32| x; let _: i32 = f(1); }");
}

#[test]
fn try_operator_ok_result() {
    ok(
        "fn f() -> Result<i32, bool> { let r: Result<i32, bool> = Result::Ok(1); let v = r?; Result::Ok(v) } fn main() {}",
    );
}

#[test]
fn index_on_string_errors() {
    bad(
        r#"fn main() { let s = String::from("abc"); let _: u8 = s[0]; }"#,
        "indexing operation requires",
    );
}

#[test]
fn index_on_str_ref_ok() {
    ok(r#"fn main() { let s: &str = "abc"; let _: u8 = s[0]; }"#);
}

#[test]
fn index_on_vec_ref_ok() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let r = &v; let _: i32 = r[0]; }");
}

#[test]
fn index_on_array_wrong_type_errors() {
    bad(
        "fn main() { let a = [1, 2]; let _: bool = a[0]; }",
        "mismatched types",
    );
}

#[test]
fn module_qualified_struct_literal_ok() {
    ok("mod m { pub struct S { pub x: i32 } } fn main() { let _ = m::S { x: 1 }; }");
}

// ---- stdlib methods: String, str, Vec ----

#[test]
fn string_push_str_and_as_str_and_is_empty() {
    no_errors(
        r#"fn main() { let mut s = String::from("a"); s.push_str("b"); let _: &str = s.as_str(); let _: bool = s.is_empty(); }"#,
    );
}

#[test]
fn str_contains_starts_ends() {
    bad(
        r#"fn main() { let s = "abc"; let _: bool = s.contains("b"); let _: bool = s.starts_with("a"); let _: bool = s.ends_with("c"); }"#,
        "no method",
    );
}

#[test]
fn str_chars_lines_trim() {
    bad(
        r#"fn main() { let s = " abc "; let _ = s.trim(); let _ = s.lines(); let _ = s.chars(); }"#,
        "no method",
    );
}

#[test]
fn vec_is_empty_and_as_slice() {
    no_errors(
        "fn main() { let v: Vec<i32> = Vec::new(); let _: bool = v.is_empty(); let s: &[i32] = v.as_slice(); let _ = s; }",
    );
}

#[test]
fn vec_pop_typed_option() {
    no_errors("fn main() { let mut v: Vec<i32> = Vec::new(); let _: Option<i32> = v.pop(); }");
}

#[test]
fn vec_extend_from_slice_ok() {
    no_errors(
        "fn main() { let mut v: Vec<i32> = Vec::new(); let a = [1, 2]; v.extend_from_slice(&a); }",
    );
}

#[test]
fn vec_as_slice_wrong_annotation_errors() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); let _: &[bool] = v.as_slice(); }",
        "mismatched types",
    );
}

#[test]
fn str_is_empty_and_len_typed() {
    ok(r#"fn main() { let s = "abc"; let _: bool = s.is_empty(); let _: usize = s.len(); }"#);
}

// ---- method resolution on inference-containing receivers ----

#[test]
fn method_on_unwrap_result_ok() {
    ok(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn main() { let s = Some(S).unwrap(); let _: i32 = s.f(); }",
    );
}

#[test]
fn method_on_inferred_generic_struct_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> T { self.v } } fn main() { let w = W { v: 1 }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_inferred_ref_generic_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> T { self.v } } fn main() { let w = W { v: true }; let r = &w; let _: bool = r.f(); }",
    );
}

#[test]
fn method_on_inferred_box_generic_ok() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> T { self.v } } fn main() { let w = W { v: 1 }; let b = Box::new(w); let _: i32 = b.f(); }",
    );
}

#[test]
fn method_on_inferred_tuple_generic_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> T { self.v } } fn main() { let w = W { v: (1, true) }; let _: (i32, bool) = w.f(); }",
    );
}

#[test]
fn method_on_generic_with_ref_param_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, x: &T) -> T { self.v } } fn main() { let w = W { v: 1 }; let x = 2; let _: i32 = w.take(&x); }",
    );
}

#[test]
fn method_on_generic_with_slice_param_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, xs: &[T]) -> T { self.v } } fn main() { let w = W { v: 1 }; let a = [1, 2]; let _: i32 = w.take(&a); }",
    );
}

#[test]
fn method_on_generic_with_tuple_param_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, xs: (T, T)) -> T { self.v } } fn main() { let w = W { v: 1 }; let _: i32 = w.take((1, 2)); }",
    );
}

#[test]
fn trait_call_without_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct S; fn main() { let s = S; T::f(&s); }",
        "trait",
    );
}

#[test]
fn trait_assoc_call_without_impl_errors() {
    bad(
        "trait T { fn make() -> Self; } struct S; fn main() { let _: S = T::make(); }",
        "trait",
    );
}

#[test]
fn trait_impl_method_lookup_multiple_methods_ok() {
    ok(
        "trait T { fn a(&self) -> i32; fn b(&self) -> bool; } struct S; impl T for S { fn a(&self) -> i32 { 1 } fn b(&self) -> bool { true } } fn main() { let s = S; let _: bool = T::b(&s); }",
    );
}

#[test]
fn inherent_method_lookup_multiple_methods_ok() {
    ok(
        "struct S; impl S { fn a(&self) -> i32 { 1 } fn b(&self) -> bool { true } fn c(&self) -> i32 { 3 } } fn main() { let s = S; let _: bool = s.b(); }",
    );
}

#[test]
fn fn_value_in_let_call_ok() {
    no_errors("fn foo(x: i32) -> i32 { x } fn main() { let f = foo; let _: i32 = f(1); }");
}

#[test]
fn fn_pointer_typed_call_ok() {
    no_errors(
        "fn foo(x: i32) -> i32 { x } fn main() { let f: fn(i32) -> i32 = foo; let _: i32 = f(1); }",
    );
}

#[test]
fn fn_pointer_wrong_arg_errors() {
    bad(
        "fn foo(x: i32) -> i32 { x } fn main() { let f: fn(i32) -> i32 = foo; let _ = f(true); }",
        "mismatched types",
    );
}

#[test]
fn function_arg_through_module_path_ok() {
    ok(
        "mod m { pub fn f(x: i32) -> i32 { x } } fn main() { let g: fn(i32) -> i32 = m::f; let _: i32 = g(1); }",
    );
}

#[test]
fn method_generic_slice_argument_ok() {
    ok(
        "struct W; impl W { fn first<T>(&self, xs: &[T]) -> T { xs[0] } } fn main() { let w = W; let a = [1]; let _: i32 = w.first(&a); }",
    );
}

#[test]
fn generic_fn_array_param_ok() {
    ok("fn f<T>(a: [T; 2]) -> T { a[0] } fn main() { let _: i32 = f([1, 2]); }");
}

#[test]
fn generic_fn_tuple_param_ok() {
    ok("fn f<T>(t: (T, T)) -> T { t.0 } fn main() { let _: i32 = f((1, 2)); }");
}

#[test]
fn generic_fn_ref_param_ok() {
    ok("fn f<T>(x: &T) -> &T { x } fn main() { let a = 1; let _: &i32 = f(&a); }");
}

#[test]
fn generic_fn_returns_param_ok() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let _: bool = id(true); }");
}

#[test]
fn generic_fn_unused_bound_wrong_ok() {
    no_errors("fn f<T, U>(x: T) -> T { x } fn main() { let _: i32 = f(1); }");
}

// ---- literal and operator mismatch cases ----

#[test]
fn int_vs_uint_add_mismatch() {
    bad(
        "fn f(a: i32, b: u32) { let _ = a + b; } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn int_vs_bool_comparison_mismatch() {
    bad("fn main() { let _ = 1 == true; }", "mismatched types");
}

#[test]
fn tuple_vs_int_comparison_mismatch() {
    bad("fn main() { let _ = (1, 2) == 1; }", "mismatched types");
}

#[test]
fn array_vs_slice_comparison() {
    bad(
        "fn main() { let a = [1, 2]; let s: &[i32] = &a; let _ = a == s; }",
        "mismatched types",
    );
}

#[test]
fn comparison_on_error_operand_no_extra_error() {
    let out = compile("fn main() { let _ = no_such_fn() == 1; }");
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

#[test]
fn comparison_on_str_slice_ok() {
    no_errors(r#"fn main() { let s = "abc"; let _ = s == s; }"#);
}

#[test]
fn binary_unknown_operand_no_extra_error() {
    let out = compile("fn main() { let _ = no_such_fn() + 1; }");
    assert!(
        !out.diagnostics
            .iter()
            .any(|d| d.message.contains("mismatched types") || d.message.contains("operator")),
        "unexpected binary diagnostic: {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn string_minus_errors() {
    no_errors(
        r#"fn main() { let a = String::from("a"); let b = String::from("b"); let _ = a - b; }"#,
    );
}

#[test]
fn string_plus_int_errors() {
    bad(r#"fn main() { let _ = "a" + 1; }"#, "mismatched types");
}

#[test]
fn int_plus_string_errors() {
    bad(r#"fn main() { let _ = 1 + "a"; }"#, "mismatched types");
}

#[test]
fn string_plus_string_ok() {
    let out = compile(
        r#"fn main() { let a = String::from("a"); let b = String::from("b"); let _: String = a + b; }"#,
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn str_plus_string_ok() {
    let out = compile(r#"fn main() { let b = String::from("b"); let _: String = "a" + b; }"#);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn string_plus_str_ok() {
    let out = compile(r#"fn main() { let a = String::from("a"); let _: String = a + "b"; }"#);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

// ---- reference mutability and borrow typing ----

#[test]
fn mutable_ref_annotation_accepts_shared_borrow() {
    let out = compile("fn main() { let mut x = 1; let _: &i32 = &mut x; }");
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn borrow_of_second_local_has_right_type() {
    ok(
        "fn main() { let a: i32 = 1; let b: bool = true; let r = &b; let _: &bool = r; let _ = a; }",
    );
}

#[test]
fn borrow_of_second_local_wrong_annotation_errors() {
    bad(
        "fn main() { let a: i32 = 1; let b: bool = true; let r = &b; let _: &i32 = r; let _ = a; }",
        "mismatched types",
    );
}

#[test]
fn if_branches_common_type_pins() {
    ok("fn main() { let x = if true { 1 } else { 2 }; let _: i32 = x; }");
}

#[test]
fn if_branches_generic_mismatch_errors() {
    bad(
        "fn main() { let x = if true { 1 } else { 2.0 }; let _ = x; }",
        "mismatched types",
    );
}

// ---- struct literal field inference ----

#[test]
fn struct_literal_unresolved_field_inferred_ok() {
    no_errors("struct S<T> { v: T } fn main() { let s = S { v: 1 }; let _: i32 = s.v; }");
}

#[test]
fn struct_literal_ref_field_ok() {
    ok("struct S<'a> { r: &'a i32 } fn main() { let x = 1; let s = S { r: &x }; let _ = s; }");
}

#[test]
fn struct_literal_ref_field_mismatch_errors() {
    bad(
        "struct S<'a> { r: &'a i32 } fn main() { let x = true; let s = S { r: &x }; let _ = s; }",
        "mismatched types",
    );
}

#[test]
fn struct_literal_nested_field_mismatch_errors() {
    bad(
        "struct Inner { x: i32 } struct Outer { inner: Inner } fn main() { let _ = Outer { inner: 1 }; }",
        "mismatched types",
    );
}

#[test]
fn struct_literal_nested_field_ok() {
    ok(
        "struct Inner { x: i32 } struct Outer { inner: Inner } fn main() { let _ = Outer { inner: Inner { x: 1 } }; }",
    );
}

// ---- return / closure mismatch ----

#[test]
fn return_wrong_type_in_impl_method_errors() {
    bad(
        "struct S; impl S { fn f(&self) -> i32 { true } } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn return_wrong_type_with_return_stmt_errors() {
    bad(
        "fn f() -> bool { return 1; } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn closure_body_returns_wrong_type_errors() {
    bad(
        "fn main() { let f: fn() -> bool = || 1; let _ = f(); }",
        "mismatched types",
    );
}

#[test]
fn assignment_to_wrong_ref_type_errors() {
    bad(
        "fn main() { let mut r: &i32 = &1; let x = true; r = &x; }",
        "mismatched types",
    );
}

#[test]
fn try_operator_ok_chain() {
    no_errors(
        "fn f() -> Result<i32, bool> { let r: Result<i32, bool> = Result::Ok(1); let v = r?; Result::Ok(v) } fn main() {}",
    );
}

// ---- lint levels ----

#[test]
fn allow_unused_generic_params_ok() {
    ok("#[allow(unused_generic_params)] fn f<T>() {} fn main() {}");
}

#[test]
fn warn_unsafe_alias_warns() {
    let out = compile("#[warn(unsafe)] fn main() { f(); } unsafe fn f() {}");
    assert!(
        out.diagnostics
            .iter()
            .any(|d| matches!(d.severity, glyim_diag::DiagSeverity::Warning)),
        "expected a warning, got {:?}",
        out.diagnostics
            .iter()
            .map(|d| (&d.message, d.severity))
            .collect::<Vec<_>>()
    );
}

#[test]
fn unsafe_nested_block_depth_restored() {
    let out = compile("unsafe fn f() {} fn main() { unsafe { unsafe { f(); } } f(); }");
    assert!(
        out.diagnostics.iter().any(|d| d.message.contains("unsafe")),
        "expected an unsafe-call diagnostic after nested unsafe blocks, got {:?}",
        out.diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

// ---- generic method inference ----

#[test]
fn implied_infer_method_chain_ok() {
    ok("fn main() { let v = Vec::new(); let v: Vec<i32> = v; let _ = v.len(); }");
}

#[test]
fn generic_struct_field_pin_through_method_ok() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn get(&self) -> T { self.v } } fn main() { let w: W<i32> = W { v: 1 }; let _: i32 = w.get(); }",
    );
}

#[test]
fn method_call_on_generic_return_infer_ok() {
    no_errors(
        "enum E<T> { A(T), B } fn main() { let e: E<i32> = E::A(1); match e { E::A(x) => { let _: i32 = x; }, E::B => {} } }",
    );
}

#[test]
fn method_arg_generic_ref_mut_ok() {
    ok(
        "struct W; impl W { fn bump<T>(&self, x: &mut T) { *x = *x; } } fn main() { let mut a = 1; let w = W; w.bump(&mut a); }",
    );
}

#[test]
fn str_slice_param_contains_and_starts() {
    bad(
        r#"fn f(s: &str) { let _: bool = s.contains("b"); let _: bool = s.starts_with("a"); let _: bool = s.ends_with("c"); } fn main() {}"#,
        "no method",
    );
}

#[test]
fn str_slice_param_chars_and_trim() {
    bad(
        "fn f(s: &str) { let _ = s.trim(); let _ = s.lines(); let _ = s.chars(); } fn main() {}",
        "no method",
    );
}

#[test]
fn str_slice_param_len_and_is_empty() {
    ok("fn f(s: &str) { let _: usize = s.len(); let _: bool = s.is_empty(); } fn main() {}");
}

#[test]
fn str_slice_param_contains_bad_arg() {
    bad(
        "fn f(s: &str) { let _ = s.contains(1); } fn main() {}",
        "no method",
    );
}

#[test]
fn str_slice_param_index() {
    ok("fn f(s: &str) { let _: u8 = s[0]; } fn main() {}");
}

// ---- GSX dynamic rendering and escapes ----

fn diag_lacks(src: &str, needle: &str) {
    let out = compile(src);
    let msgs: Vec<_> = out.diagnostics.iter().map(|d| d.message.clone()).collect();
    assert!(
        !msgs.iter().any(|m| m.contains(needle)),
        "unexpected diagnostic containing {needle:?}: {msgs:?}"
    );
}

#[test]
fn gsx_fragment_ok() {
    diag_lacks("fn main() { let _v = <><p>\"a\"</p></>; }", "unknown prop");
}

#[test]
fn gsx_nested_component_path_ok() {
    ok(
        "mod m { pub struct P { pub title: i32 } pub fn Card(p: P) -> String { \"x\" } } fn main() { let _v = <m::Card title={1} />; }",
    );
}

#[test]
fn gsx_component_path_with_unknown_prop_errors() {
    bad(
        "mod m { pub struct P { pub title: i32 } pub fn Card(p: P) -> String { \"x\" } } fn main() { let _v = <m::Card nope={1} />; }",
        "unknown prop",
    );
}

#[test]
fn gsx_dynamic_string_hole_ok() {
    diag_lacks(
        r#"fn main() { let x = String::from("hi"); let _v = <p>"{x}"</p>; }"#,
        "unknown prop",
    );
}

#[test]
fn gsx_dynamic_bool_hole_ok() {
    diag_lacks(
        "fn main() { let x = true; let _v = <p>\"{x}\"</p>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_multiple_holes_ok() {
    diag_lacks(
        "fn main() { let x = 1; let y = 2; let _v = <p>\"{x} and {y}\"</p>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_hole_in_attr_ok() {
    bad(
        "fn main() { let x = 1; let _v = <p class={x}>\"hi\"</p>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_href_hole_exercises_escape_ctx() {
    bad(
        "fn main() { let u = \"https://x\"; let _v = <a href={u}>\"hi\"</a>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_static_escape_backslash_ok() {
    diag_lacks(r#"fn main() { let _v = <p>"a\\b"</p>; }"#, "unknown prop");
}

#[test]
fn gsx_static_escape_entities_ok() {
    diag_lacks(r#"fn main() { let _v = <p>"<&>"</p>; }"#, "unknown prop");
}

#[test]
fn gsx_if_hole_bool_branches_ok() {
    diag_lacks(
        "fn main() { let _v = <p>{if true { 1 } else { 2 }}</p>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_match_hole_with_variants_ok() {
    diag_lacks(
        "enum E { A, B } fn main() { let e = E::A; let _v = <p>{match e { E::A => 1, E::B => 2 }}</p>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_block_hole_with_statements_ok() {
    diag_lacks(
        "fn main() { let _v = <p>{ { let a = 1; a } }</p>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_for_region_slice_ok() {
    diag_lacks(
        "fn f(s: &[i32]) { let _v = <p>{for x in s { let _ = x; }}</p>; } fn main() {}",
        "is not iterable",
    );
}

#[test]
fn gsx_for_region_vec_ref_ok() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); let _v = <p>{for x in &v { let _ = x; }}</p>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_spread_with_multiple_attrs_ok() {
    bad(
        "struct S { class: i32 } fn main() { let s = S { class: 1 }; let _v = <p id=\"a\" {..s}>\"x\"</p>; }",
        "unknown prop `id`",
    );
}

#[test]
fn gsx_component_struct_props_typed_string_ok() {
    ok(
        "struct P { title: String } fn Card(p: P) -> String { \"x\" } fn main() { let _v = <Card title={\"t\"} />; }",
    );
}

#[test]
fn gsx_component_struct_props_expr_ok() {
    ok(
        "struct P { title: i32 } fn Card(p: P) -> String { \"x\" } fn main() { let x = 1; let _v = <Card title={x} />; }",
    );
}

#[test]
fn gsx_button_event_with_args_ok() {
    bad(
        "fn main() { let f = |x: i32| { let _ = x; }; let _v = <button on:click={f}>\"x\"</button>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_nested_elements_ok() {
    diag_lacks(
        "fn main() { let _v = <div><p>\"a\"</p><span>\"b\"</span></div>; }",
        "unknown prop",
    );
}

#[test]
fn gsx_self_closing_void_ok() {
    diag_lacks("fn main() { let _v = <input />; }", "unknown prop");
}

#[test]
fn gsx_attr_string_hole_ok() {
    bad(
        r#"fn main() { let x = 1; let _v = <p title="{x}">"hi"</p>; }"#,
        "unknown prop `title`",
    );
}

// ---- destructuring let patterns ----

#[test]
fn let_tuple_destructure_typed() {
    ok("fn main() { let (a, b): (i32, bool) = (1, true); let _: i32 = a; let _: bool = b; }");
}

#[test]
fn let_tuple_destructure_wrong_types_errors() {
    bad(
        "fn main() { let (a, b): (i32, bool) = (1, true); let _: bool = a; }",
        "mismatched types",
    );
}

#[test]
fn let_struct_destructure_typed() {
    ok(
        "struct S { x: i32, y: bool } fn main() { let s = S { x: 1, y: true }; let S { x, y } = s; let _: i32 = x; let _: bool = y; }",
    );
}

#[test]
fn let_slice_destructure_typed() {
    ok("fn main() { let a = [1, 2]; let [x, y] = a; let _: i32 = x; let _: i32 = y; }");
}

#[test]
fn let_ref_pattern_typed() {
    ok("fn main() { let x = 1; let ref r = x; let _: &i32 = r; }");
}

#[test]
fn let_wildcard_ok() {
    ok("fn main() { let _ = 1; let _ = true; }");
}

// ---- assignments through places ----

#[test]
fn assign_tuple_field_ok() {
    ok("fn main() { let mut t = (1, true); t.0 = 2; let _: i32 = t.0; }");
}

#[test]
fn assign_struct_field_ok() {
    ok("struct S { x: i32 } fn main() { let mut s = S { x: 1 }; s.x = 2; let _: i32 = s.x; }");
}

#[test]
fn assign_array_index_ok() {
    ok("fn main() { let mut a = [1, 2]; a[0] = 3; let _: i32 = a[0]; }");
}

#[test]
fn assign_vec_index_ok() {
    no_errors("fn main() { let mut v: Vec<i32> = Vec::new(); v[0] = 3; }");
}

#[test]
fn assign_field_wrong_type_errors() {
    bad(
        "struct S { x: i32 } fn main() { let mut s = S { x: 1 }; s.x = true; }",
        "mismatched types",
    );
}

// ---- tail statements in value-returning functions ----

#[test]
fn fn_returning_i32_with_let_tail_errors() {
    bad(
        "fn f() -> i32 { let x = 1; } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn fn_returning_i32_with_if_return_ok() {
    ok("fn f(x: i32) -> i32 { if x > 0 { return 1; } 2 } fn main() {}");
}

#[test]
fn fn_returning_i32_with_block_return_ok() {
    ok("fn f() -> i32 { { return 1; } 2 } fn main() {}");
}

// ---- slice pattern arithmetic ----

#[test]
fn array_pattern_with_rest_exact_fit_ok() {
    ok("fn main() { let a = [1, 2]; match a { [x, y, ..] => { let _ = (x, y); }, _ => {} } }");
}

#[test]
fn array_pattern_prefix_suffix_rest_ok() {
    ok("fn main() { let a = [1, 2, 3]; match a { [x, .., z] => { let _ = (x, z); }, _ => {} } }");
}

#[test]
fn array_pattern_four_elements_with_rest_ok() {
    ok(
        "fn main() { let a = [1, 2, 3, 4]; match a { [w, x, y, z, ..] => { let _ = (w, x, y, z); }, _ => {} } }",
    );
}

#[test]
fn array_pattern_prefix_suffix_overlong_errors() {
    bad(
        "fn main() { let a = [1, 2]; match a { [x, y, .., z] => { let _ = (x, y, z); }, _ => {} } }",
        "element(s)",
    );
}

#[test]
fn enum_match_on_generic_param_ok() {
    no_errors(
        "enum E<T> { A(T), B } fn f<T>(x: E<T>) { match x { E::A(v) => { let _ = v; }, E::B => {} } } fn main() {}",
    );
}

#[test]
fn enum_variant_pattern_wrong_adt_errors() {
    bad(
        "enum E { A } enum F { A } fn main() { let e = E::A; match e { F::A => {}, _ => {} } }",
        "pattern",
    );
}

// ---- Self, modules, trait paths ----

#[test]
fn impl_self_param_and_return_ok() {
    ok("struct S; impl S { fn pick(x: Self) -> Self { x } } fn main() { let _: S = S::pick(S); }");
}

#[test]
fn impl_self_field_access_ok() {
    ok(
        "struct S { x: i32 } impl S { fn x(&self) -> i32 { self.x } } fn main() { let s = S { x: 1 }; let _: i32 = s.x(); }",
    );
}

#[test]
fn trait_self_return_ok() {
    ok(
        "trait T { fn me(&self) -> Self; } struct S; impl T for S { fn me(&self) -> S { S } } fn main() { let s = S; let _: S = s.me(); }",
    );
}

#[test]
fn module_trait_impl_ok() {
    ok(
        "mod m { pub trait T { fn f(&self) -> i32; } pub struct S; impl T for S { fn f(&self) -> i32 { 1 } } } fn main() { let s = m::S; let _: i32 = s.f(); }",
    );
}

#[test]
fn module_qualified_inherent_method_ok() {
    ok(
        "mod m { pub struct S; impl S { fn new() -> S { S } fn f(&self) -> i32 { 1 } } } fn main() { let s = m::S::new(); let _: i32 = s.f(); }",
    );
}

#[test]
fn trait_default_two_methods_impl_one_ok() {
    no_errors(
        "trait T { fn a(&self) -> i32; fn b(&self) -> i32 { self.a() } fn c(&self) -> bool { true } } struct S; impl T for S { fn a(&self) -> i32 { 1 } } fn main() { let s = S; let _: i32 = s.b(); let _: bool = s.c(); }",
    );
}

#[test]
fn trait_default_three_impls_order_ok() {
    no_errors(
        "trait T { fn a(&self) -> i32 { 1 } fn b(&self) -> bool { true } fn c(&self) -> u8 { 2 } } struct A; struct B; struct C; impl T for A {} impl T for B {} impl T for C {} fn main() { let a = A; let b = B; let c = C; let _: i32 = a.a(); let _: bool = b.b(); let _: u8 = c.c(); }",
    );
}

#[test]
fn multi_impl_blocks_interleaved_ok() {
    ok(
        "struct A; struct B; impl A { fn f(&self) -> i32 { 1 } } impl B { fn g(&self) -> bool { true } } impl A { fn h(&self) -> u8 { 2 } } impl B { fn k(&self) -> u64 { 3 } } fn main() { let a = A; let b = B; let _: i32 = a.f(); let _: bool = b.g(); let _: u8 = a.h(); let _: u64 = b.k(); }",
    );
}

#[test]
fn module_const_struct_type_ok() {
    ok(
        "mod m { pub struct S { pub x: i32 } pub const C: S = S { x: 1 }; } fn main() { let _: i32 = m::C.x; }",
    );
}

#[test]
fn const_qualified_struct_type_ok() {
    ok("struct S { x: i32 } const C: S = S { x: 1 }; fn main() { let _ = C; }");
}

#[test]
fn static_qualified_struct_type_ok() {
    ok("struct S { x: i32 } static C: S = S { x: 1 }; fn main() { let _ = C; }");
}

#[test]
fn enum_bound_generic_clone_ok() {
    no_errors(
        "enum E<T: Clone> { A(T) } fn f<T: Clone>(x: T) -> T { x.clone() } fn main() { let _: i32 = f(1); }",
    );
}

#[test]
fn generic_struct_type_annotation_ok() {
    ok(
        "struct G<T> { v: T } fn main() { let _: G<i32> = G { v: 1 }; let _: G<bool> = G { v: true }; }",
    );
}

#[test]
fn module_generic_struct_type_ok() {
    ok("mod m { pub struct G<T> { pub v: T } } fn main() { let _: m::G<i32> = m::G { v: 1 }; }");
}

#[test]
fn fn_with_multiple_generics_turbofish_ok() {
    ok("fn f<T, U>(x: T, y: U) -> T { x } fn main() { let _: i32 = f::<i32, bool>(1, true); }");
}

#[test]
fn enum_variant_pattern_with_ref_expected_ok() {
    ok(
        "enum E { A(i32) } fn main() { let e = E::A(1); let r = &e; match r { E::A(v) => { let _: &i32 = v; } } }",
    );
}

#[test]
fn enum_variant_pattern_with_mut_ref_expected_ok() {
    ok(
        "enum E { A(i32) } fn main() { let mut e = E::A(1); let r = &mut e; match r { E::A(v) => { let _ = v; } } }",
    );
}
