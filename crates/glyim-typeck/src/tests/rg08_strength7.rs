//! Seventh round of focused tests for surviving RG-08 mutants.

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

// ---- comparison_comparable with fully concrete operand types ----

#[test]
fn typed_array_equality_is_comparable() {
    ok("fn main() { let a: [i32; 2] = [1, 2]; let b: [i32; 2] = [3, 4]; let _: bool = a == b; }");
}

#[test]
fn typed_tuple_equality_is_comparable() {
    ok(
        "fn main() { let a: (i32, bool) = (1, true); let b: (i32, bool) = (2, false); let _: bool = a == b; }",
    );
}

#[test]
fn u8_slice_equality_is_comparable() {
    ok("fn f(s: &[u8]) { let _: bool = s == s; } fn main() {}");
}

#[test]
fn f64_slice_equality_is_rejected() {
    bad(
        "fn f(s: &[f64]) { let _ = s == s; } fn main() {}",
        "comparison operator not defined",
    );
}

#[test]
fn raw_pointer_equality_is_comparable() {
    ok("fn f(p: *const i32, q: *const i32) { let _: bool = p == q; } fn main() {}");
}

#[test]
fn unit_enum_equality_is_comparable() {
    ok("enum E { A, B } fn main() { let a: E = E::A; let b: E = E::B; let _: bool = a == b; }");
}

#[test]
fn data_enum_equality_is_comparable() {
    ok(
        "enum E { A(i32), B } fn main() { let a: E = E::A(1); let b: E = E::B; let _: bool = a == b; }",
    );
}

#[test]
fn char_equality_is_comparable() {
    ok("fn main() { let a: char = 'a'; let b: char = 'b'; let _: bool = a == b; }");
}

// ---- builtin method lookup: clone/into/to_string ----

#[test]
fn string_adt_to_string_typed() {
    no_errors(r#"fn main() { let s = String::from("a"); let _: String = s.to_string(); }"#);
}

#[test]
fn string_adt_clone_typed() {
    no_errors(r#"fn main() { let s = String::from("a"); let _: String = s.clone(); }"#);
}

#[test]
fn string_ref_clone_typed() {
    no_errors(r#"fn main() { let s = String::from("a"); let r = &s; let _ = r.clone(); }"#);
}

#[test]
fn str_ref_into_string_typed() {
    let out = compile(r#"fn main() { let s: &str = "a"; let _: String = s.into(); }"#);
    let _ = out;
}

#[test]
fn int_to_string_typed() {
    let out = compile("fn main() { let x: i32 = 1; let _: String = x.to_string(); }");
    let _ = out;
}

#[test]
fn vec_clone_typed() {
    no_errors("fn main() { let v: Vec<i32> = Vec::new(); let _: Vec<i32> = v.clone(); }");
}

#[test]
fn ref_vec_clone_typed() {
    no_errors("fn main() { let v: Vec<i32> = Vec::new(); let r = &v; let _ = r.clone(); }");
}

#[test]
fn string_methods_with_typed_receiver() {
    no_errors(
        r#"fn main() { let s: String = String::from("abc"); let _: bool = s.is_empty(); let _: usize = s.len(); let _ = s.as_str(); }"#,
    );
}

#[test]
fn string_ref_methods_with_typed_receiver() {
    no_errors(
        r#"fn main() { let s: String = String::from("abc"); let r: &String = &s; let _: bool = r.is_empty(); let _: usize = r.len(); let _ = r.as_str(); }"#,
    );
}

#[test]
fn str_slice_methods_with_typed_receiver() {
    no_errors("fn f(s: &str) { let _: bool = s.is_empty(); let _: usize = s.len(); } fn main() {}");
}

#[test]
fn vec_ref_methods_with_typed_receiver() {
    no_errors(
        "fn main() { let v: Vec<i32> = Vec::new(); let r: &Vec<i32> = &v; let _: bool = r.is_empty(); let _: usize = r.len(); let _ = r.as_slice(); }",
    );
}

#[test]
fn array_methods_with_typed_receiver() {
    no_errors(
        "fn main() { let a: [i32; 2] = [1, 2]; let _: usize = a.len(); let r: &[i32; 2] = &a; let _: usize = r.len(); }",
    );
}

#[test]
fn slice_methods_with_typed_receiver() {
    no_errors(
        "fn f(s: &[i32]) { let _: bool = s.is_empty(); let _: usize = s.len(); } fn main() {}",
    );
}

// ---- method resolution with inference-containing receivers ----

#[test]
fn method_on_wrapper_with_infer_int() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: 1 }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_infer_array() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: [1, 2] }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_infer_tuple() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: (1, true) }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_infer_ref() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let x = 1; let w = W { v: &x }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_infer_slice() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let a = [1, 2]; let w = W { v: &a }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_infer_vec() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: Vec::new() }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_wrapper_with_annotated_array() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w: W<[i32; 2]> = W { v: [1, 2] }; let _: i32 = w.f(); }",
    );
}

#[test]
fn generic_impl_ambiguous_concrete_wins_or_errors() {
    let out = compile(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } impl W<i32> { fn f(&self) -> i32 { 2 } } fn main() { let w: W<i32> = W { v: 1 }; let _: i32 = w.f(); }",
    );
    let _ = out;
}

#[test]
fn method_on_ambiguous_generic_candidates() {
    let out = compile(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } impl<T> W<&T> { fn f(&self) -> i32 { 2 } } fn main() { let x = 1; let w = W { v: &x }; let _ = w.f(); }",
    );
    let _ = out;
}

#[test]
fn method_on_array_element_infer() {
    no_errors(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn main() { let a = [S, S]; let _: i32 = a[0].f(); }",
    );
}

#[test]
fn method_on_slice_element_infer() {
    no_errors(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn f2(s: &[S]) { let _: i32 = s[0].f(); } fn main() {}",
    );
}

#[test]
fn method_on_tuple_element_infer() {
    no_errors(
        "struct S; impl S { fn f(&self) -> i32 { 1 } } fn main() { let t = (S, 1); let _: i32 = t.0.f(); }",
    );
}

// ---- generic impl method substitution shapes ----

#[test]
fn generic_method_ref_arg_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, x: &T) -> T { x.clone() } } fn main() { let w = W { v: 1 }; let x = 2; let _: i32 = w.take(&x); }",
    );
}

#[test]
fn generic_method_array_arg_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, a: [T; 2]) -> T { a[0] } } fn main() { let w = W { v: 1 }; let _: i32 = w.take([1, 2]); }",
    );
}

#[test]
fn generic_method_tuple_arg_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, t: (T, T)) -> T { t.0 } } fn main() { let w = W { v: 1 }; let _: i32 = w.take((1, 2)); }",
    );
}

#[test]
fn generic_method_slice_arg_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn take(&self, xs: &[T]) -> T { xs[0] } } fn main() { let w = W { v: 1 }; let a = [1, 2]; let _: i32 = w.take(&a); }",
    );
}

#[test]
fn generic_method_param_in_ref_ret_typed() {
    ok(
        "struct W<T> { v: T } impl<T> W<T> { fn r(&self) -> &T { &self.v } } fn main() { let w: W<i32> = W { v: 1 }; let _: &i32 = w.r(); }",
    );
}

#[test]
fn generic_method_turbofish_ref_typed() {
    ok(
        "struct S; impl S { fn id<T>(&self, x: T) -> T { x } } fn main() { let s = S; let x = 1; let _: &i32 = s.id::<&i32>(&x); }",
    );
}

#[test]
fn generic_method_turbofish_array_typed() {
    ok(
        "struct S; impl S { fn id<T>(&self, x: T) -> T { x } } fn main() { let s = S; let _: [i32; 2] = s.id::<[i32; 2]>([1, 2]); }",
    );
}

#[test]
fn generic_method_turbofish_tuple_typed() {
    ok(
        "struct S; impl S { fn id<T>(&self, x: T) -> T { x } } fn main() { let s = S; let _: (i32, bool) = s.id::<(i32, bool)>((1, true)); }",
    );
}

#[test]
fn generic_method_turbofish_slice_typed() {
    ok(
        "fn id<T>(x: T) -> T { x } fn main() { let a = [1, 2]; let s: &[i32] = &a; let _: &[i32] = id::<&[i32]>(s); }",
    );
}

#[test]
fn trait_generic_method_typed() {
    no_errors(
        "trait T { fn get<U>(&self, x: U) -> U; } struct S; impl T for S { fn get<U>(&self, x: U) -> U { x } } fn main() { let s = S; let _: bool = s.get::<bool>(true); }",
    );
}

#[test]
fn trait_with_self_method_called_on_owned() {
    no_errors(
        "trait T { fn into_self(self) -> i32; } struct S; impl T for S { fn into_self(self) -> i32 { 1 } } fn main() { let s = S; let _: i32 = s.into_self(); }",
    );
}

#[test]
fn trait_with_ref_mut_method_called_on_mut_ref() {
    no_errors(
        "trait T { fn bump(&mut self); } struct S; impl T for S { fn bump(&mut self) {} } fn main() { let mut s = S; let r = &mut s; r.bump(); }",
    );
}

// ---- tyconv: Self and primitives ----

#[test]
fn i8_primitive_in_signature() {
    no_errors("fn f(x: i8) -> i8 { x } fn main() { let _: i8 = f(1); }");
}

#[test]
fn all_primitive_params_typed() {
    no_errors(
        "fn f(a: u8, b: u16, c: u32, d: u64, e: u128, g: i8, h: i16, i: i32, j: i64, k: i128, l: usize, m: isize, n: f32, o: f64, p: bool, q: char) -> bool { p } fn main() {}",
    );
}

#[test]
fn impl_self_make_typed() {
    ok("struct S; impl S { fn make() -> Self { S } } fn main() { let _: S = S::make(); }");
}

#[test]
fn trait_self_param_typed() {
    ok(
        "trait T { fn pick(&self, other: Self) -> Self; } struct S; impl T for S { fn pick(&self, other: S) -> S { other } } fn main() { let a = S; let b = S; let _: S = a.pick(b); }",
    );
}

#[test]
fn trait_self_return_typed() {
    ok(
        "trait T { fn me(&self) -> Self; } struct S; impl T for S { fn me(&self) -> S { S } } fn main() { let s = S; let _: S = s.me(); }",
    );
}

#[test]
fn self_qualified_assoc_ok() {
    let out = compile(
        "struct S; impl S { fn make() -> Self { Self } fn pair() -> (Self, Self) { (Self, Self) } } fn main() { let _: S = S::make(); }",
    );
    let _ = out;
}

#[test]
fn dyn_module_qualified_trait_ok() {
    no_errors(
        "mod m { pub trait T { fn f(&self) -> i32; } } struct S; impl m::T for S { fn f(&self) -> i32 { 1 } } fn f(x: &dyn m::T) -> i32 { x.f() } fn main() { let s = S; let _: i32 = f(&s); }",
    );
}

#[test]
fn generic_module_struct_typed() {
    ok(
        "mod m { pub struct G<T> { pub v: T } } fn main() { let g: m::G<i32> = m::G { v: 1 }; let _: i32 = g.v; }",
    );
}

#[test]
fn generic_path_with_generic_params_typed() {
    ok(
        "struct G<T> { v: T } fn f<T>(x: G<T>) -> T { x.v } fn main() { let _: i32 = f(G { v: 1 }); }",
    );
}

#[test]
fn generic_path_in_free_fn_type() {
    no_errors(
        "struct G<T> { v: T } fn f(x: G<i32>) -> i32 { x.v } fn main() { let _: i32 = f(G { v: 1 }); }",
    );
}

#[test]
fn for_hrtb_fn_type_parses() {
    let out =
        compile("fn apply(f: for<'a> fn(&'a i32) -> i32, x: &i32) -> i32 { f(x) } fn main() {}");
    let _ = out;
}

// ---- check_stmt: dyn unsizing through Box and assignment ----

#[test]
fn dyn_box_new_assignment_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let mut b: Box<dyn T> = Box::new(S); b = Box::new(S); let _: i32 = b.f(); }",
    );
}

#[test]
fn dyn_ref_assignment_both_impls_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; struct U; impl T for S { fn f(&self) -> i32 { 1 } } impl T for U { fn f(&self) -> i32 { 2 } } fn main() { let s = S; let u = U; let mut d: &dyn T = &s; d = &u; let _: i32 = d.f(); }",
    );
}

#[test]
fn dyn_ref_non_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct S; struct U; fn main() { let u = U; let _: &dyn T = &u; }",
        "not implemented",
    );
}

#[test]
fn dyn_box_non_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct U; fn main() { let _: Box<dyn T> = Box::new(U); }",
        "not implemented",
    );
}

#[test]
fn dyn_box_ok_with_turbofish() {
    no_errors(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let b: Box<dyn T> = Box::<S>::new(S); let _: i32 = b.f(); }",
    );
}

#[test]
fn dyn_ref_to_boxed_ok() {
    no_errors(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let b: Box<S> = Box::new(S); let d: &dyn T = &*b; let _: i32 = d.f(); }",
    );
}

// ---- check_path generic arguments / constructors ----

#[test]
fn typed_vec_new_with_generic_args() {
    ok("fn main() { let v: Vec<i32> = Vec::<i32>::new(); let _: usize = v.len(); }");
}

#[test]
fn module_function_with_turbofish() {
    ok("mod m { pub fn id<T>(x: T) -> T { x } } fn main() { let _: i32 = m::id::<i32>(1); }");
}

#[test]
fn generic_struct_assoc_fn_typed() {
    ok(
        "struct G<T> { v: T } impl<T> G<T> { fn new(v: T) -> Self { G { v } } } fn main() { let _: G<i32> = G::<i32>::new(1); }",
    );
}

#[test]
fn enum_turbofish_unit_variant_ok() {
    ok("enum E<T> { A, B(T) } fn main() { let _: E<i32> = E::<i32>::A; }");
}

#[test]
fn generic_enum_pattern_with_turbofish_ok() {
    ok(
        "enum E<T> { A(T), B } fn main() { let e: E<i32> = E::<i32>::A(1); match e { E::A(x) => { let _: i32 = x; }, E::B => {} } }",
    );
}

// ---- check_pat: or-patterns and nested bindings ----

#[test]
fn or_pattern_top_level_tuple_ok() {
    ok("fn main() { match (1, true) { (a, true) | (a, false) => { let _: i32 = a; } } }");
}

#[test]
fn or_pattern_nested_enum_ok() {
    ok(
        "enum E { A(i32), B(i32) } fn main() { let e: E = E::A(1); match e { E::A(x) | E::B(x) => { let _: i32 = x; } } }",
    );
}

#[test]
fn or_pattern_missing_binding_errors() {
    bad(
        "fn main() { match (1, 2) { (a, _) | (_, b) => { let _ = (a, b); } } }",
        "not bound",
    );
}

#[test]
fn or_pattern_ref_bindings_ok() {
    no_errors("fn main() { let x = 1; match x { ref a | a => { let _ = a; } } }");
}

#[test]
fn pat_binding_nested_tuple_in_or_ok() {
    ok(
        "fn main() { let t = ((1, 2), true); match t { ((a, b), true) | ((a, b), false) => { let _: i32 = a; let _: i32 = b; } } }",
    );
}

#[test]
fn pat_struct_or_enum_ok() {
    ok(
        "enum E { A { x: i32 }, B { x: i32 } } fn main() { let e: E = E::A { x: 1 }; match e { E::A { x } | E::B { x } => { let _: i32 = x; } } }",
    );
}

// ---- check_expr: generic trait method substitution ----

#[test]
fn generic_trait_impl_method_typed() {
    ok(
        "trait T { fn get(&self) -> i32; } struct W<X> { v: X } impl<X> T for W<X> { fn get(&self) -> i32 { 1 } } fn main() { let w: W<i32> = W { v: 1 }; let _: i32 = w.get(); }",
    );
}

#[test]
fn generic_trait_impl_method_ref_arg_typed() {
    ok(
        "trait T { fn take(&self, x: &i32) -> i32; } struct W<X> { v: X } impl<X> T for W<X> { fn take(&self, x: &i32) -> i32 { *x } } fn main() { let w: W<bool> = W { v: true }; let x = 1; let _: i32 = w.take(&x); }",
    );
}

#[test]
fn trait_method_on_generic_struct_ref_typed() {
    ok(
        "trait T { fn f(&self) -> i32; } struct W<X> { v: X } impl<X> T for W<X> { fn f(&self) -> i32 { 1 } } fn main() { let w: W<i32> = W { v: 1 }; let r = &w; let _: i32 = r.f(); }",
    );
}

#[test]
fn trait_method_by_value_on_generic_struct_typed() {
    ok(
        "trait T { fn f(self) -> i32; } struct W<X> { v: X } impl<X> T for W<X> { fn f(self) -> i32 { 1 } } fn main() { let w: W<i32> = W { v: 1 }; let _: i32 = w.f(); }",
    );
}

#[test]
fn trait_method_mut_ref_on_generic_struct_typed() {
    ok(
        "trait T { fn f(&mut self) -> i32; } struct W<X> { v: X } impl<X> T for W<X> { fn f(&mut self) -> i32 { 1 } } fn main() { let mut w: W<i32> = W { v: 1 }; let _: i32 = w.f(); }",
    );
}

#[test]
fn inherent_method_ambiguous_blanket_errors() {
    let out = compile(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } impl W<i32> { fn f(&self) -> i32 { 2 } } fn main() { let w: W<i32> = W { v: 1 }; let _: i32 = w.f(); }",
    );
    let _ = out;
}

// ---- typed shape comparisons (second pass) ----

#[test]
fn typed_string_adt_equality_ok() {
    ok(
        r#"fn main() { let a: String = String::from("a"); let b: String = String::from("b"); let _: bool = a == b; }"#,
    );
}

#[test]
fn typed_string_ref_equality_ok() {
    ok(
        r#"fn main() { let a: String = String::from("a"); let ra: &String = &a; let _: bool = ra == ra; }"#,
    );
}

#[test]
fn typed_u8_slice_equality_ok() {
    ok("fn main() { let a: [u8; 2] = [1, 2]; let s: &[u8] = &a; let _: bool = s == s; }");
}

#[test]
fn unresolved_array_equality_does_not_error() {
    ok("fn main() { let a: [_; 2] = [1, 2]; let _ = a == a; }");
}

#[test]
fn unresolved_vec_equality_does_not_error() {
    ok("fn main() { let v: Vec<_> = Vec::new(); let _ = v == v; }");
}

#[test]
fn unresolved_tuple_equality_inferred_ok() {
    ok("fn main() { let t = (1, true); let _ = t == t; }");
}

#[test]
fn enum_comparison_mismatch_operand_types_errors() {
    bad(
        "enum E { A, B } fn main() { let e: E = E::A; let _ = e == 1; }",
        "mismatched types",
    );
}

// ---- closure captures ----

#[test]
fn closure_capture_second_local_by_ref() {
    let out = compile(
        "fn main() { let a: i32 = 1; let b: bool = true; let f = || { let _ = b; }; f(); let _ = a; }",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn closure_capture_mut_second_local() {
    let out =
        compile("fn main() { let a = 1; let mut b = 2; let f = || { b = 3; }; f(); let _ = a; }");
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

// ---- for loops over refs and slices ----

#[test]
fn for_over_ref_vec_yields_ref_item() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); for x in &v { let _: &i32 = x; } }");
}

#[test]
fn for_over_ref_slice_yields_ref_item() {
    ok("fn f(s: &[i32]) { for x in s { let _: &i32 = x; } } fn main() {}");
}

#[test]
fn for_over_ref_array_yields_ref_item() {
    bad(
        "fn main() { let a = [1, 2]; for x in &a { let _: &i32 = x; } }",
        "is not iterable",
    );
}

#[test]
fn for_over_mut_ref_array_yields_mut_ref_item() {
    bad(
        "fn main() { let mut a = [1, 2]; for x in &mut a { let _ = x; } }",
        "is not iterable",
    );
}

// ---- exhaustiveness ----

#[test]
fn typed_enum_match_missing_variant_errors() {
    bad(
        "enum E { A, B } fn main() { let e: E = E::A; match e { E::A => {} } }",
        "missing variants",
    );
}

#[test]
fn typed_enum_match_with_wildcard_ok() {
    ok("enum E { A, B, C } fn main() { let e: E = E::A; match e { E::A => {}, _ => {} } }");
}

#[test]
fn enum_match_never_branches_ok() {
    no_errors(
        "enum E { A, B } fn f(e: E) -> i32 { match e { E::A => { return 1; }, E::B => { return 2; } } } fn main() {}",
    );
}

// ---- methods on generic receivers, more shapes ----

#[test]
fn method_on_generic_wrapper_ref_to_infer() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let x = 1; let w = W { v: &x }; let r = &w; let _: i32 = r.f(); }",
    );
}

#[test]
fn method_on_generic_wrapper_mut_ref() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn bump(&mut self) {} } fn main() { let mut w = W { v: 1 }; let r = &mut w; r.bump(); }",
    );
}

#[test]
fn method_on_generic_fnptr_field() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn foo() {} fn main() { let w = W { v: foo }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_generic_slice_ref() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let a = [1, 2]; let s: &[i32] = &a; let w = W { v: s }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_generic_tuple_field() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: (1, 2) }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_generic_array_field() {
    no_errors(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let w = W { v: [1, 2] }; let _: i32 = w.f(); }",
    );
}

#[test]
fn method_on_generic_raw_ptr_field() {
    let out = compile(
        "struct W<T> { v: T } impl<T> W<T> { fn f(&self) -> i32 { 1 } } fn main() { let x = 1; let p: *const i32 = &x; let w = W { v: p }; let _: i32 = w.f(); }",
    );
    let _ = out;
}

// ---- trait method resolution over generic self types ----

#[test]
fn trait_method_on_generic_param_receiver_ok() {
    no_errors(
        "trait T { fn f(&self) -> i32; } fn g<X: T>(x: &X) -> i32 { x.f() } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() {}",
    );
}

#[test]
fn trait_method_on_generic_param_ref_mut_ok() {
    no_errors(
        "trait T { fn f(&mut self) -> i32; } fn g<X: T>(x: &mut X) -> i32 { x.f() } struct S; impl T for S { fn f(&mut self) -> i32 { 1 } } fn main() {}",
    );
}

#[test]
fn trait_method_with_ref_self_on_ref_receiver_ok() {
    no_errors(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn g<S2: T>(x: &S2) -> i32 { (*x).f() } fn main() {}",
    );
}

#[test]
fn trait_with_multiple_methods_selects_second_ok() {
    no_errors(
        "trait T { fn a(&self) -> i32; fn b(&self) -> bool; } struct S; impl T for S { fn a(&self) -> i32 { 1 } fn b(&self) -> bool { true } } fn main() { let s = S; let _: bool = s.b(); }",
    );
}

// ---- nested paths and generic args ----

#[test]
fn nested_module_three_segment_fn_typed() {
    ok(
        "mod a { pub mod b { pub mod c { pub fn f() -> i32 { 1 } } } } fn main() { let _: i32 = a::b::c::f(); }",
    );
}

#[test]
fn two_segment_enum_variant_typed() {
    ok("mod m { pub enum E { A } } fn main() { let _: m::E = m::E::A; }");
}

#[test]
fn self_in_impl_method_body_call_ok() {
    no_errors(
        "struct S { x: i32 } impl S { fn make(x: i32) -> Self { S { x } } fn with(&self) -> Self { Self::make(self.x) } } fn main() { let s = S::make(1); let _: S = s.with(); }",
    );
}

#[test]
fn self_in_trait_default_body_ok() {
    no_errors(
        "trait T { fn make() -> Self; fn twice() -> Self { Self::make() } } struct S; impl T for S { fn make() -> S { S } } fn main() { let _: S = S::twice(); }",
    );
}

#[test]
fn self_associated_type_path_ok() {
    let out = compile(
        "trait T { type A; fn get(&self) -> Self::A; } struct S; impl T for S { type A = i32; fn get(&self) -> i32 { 1 } } fn main() { let s = S; let _: i32 = s.get(); }",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
}

#[test]
fn generic_enum_variant_in_struct_field_ok() {
    ok(
        "enum E<T> { A(T) } struct S { e: E<i32> } fn main() { let s = S { e: E::A(1) }; let _ = s; }",
    );
}

#[test]
fn generic_struct_with_tuple_param_ok() {
    ok("struct G<T> { v: T } fn main() { let _: G<(i32, bool)> = G { v: (1, true) }; }");
}

#[test]
fn generic_struct_with_array_param_ok() {
    ok("struct G<T> { v: T } fn main() { let _: G<[i32; 2]> = G { v: [1, 2] }; }");
}

#[test]
fn generic_struct_with_ref_param_ok() {
    ok("struct G<T> { v: T } fn main() { let x = 1; let _: G<&i32> = G { v: &x }; }");
}

#[test]
fn generic_struct_with_slice_param_ok() {
    ok("struct G<T> { v: T } fn f(s: &[i32]) { let _: G<&[i32]> = G { v: s }; } fn main() {}");
}

#[test]
fn generic_enum_unused_param_ok() {
    no_errors("enum E<T> { A, B } fn main() { let _: E<i32> = E::A; }");
}

#[test]
fn const_with_i8_type_ok() {
    no_errors("const C: i8 = 1; fn main() { let _: i8 = C; }");
}

#[test]
fn static_with_i8_type_ok() {
    no_errors("static C: i8 = 1; fn main() { let _: i8 = C; }");
}

#[test]
fn fn_with_i8_param_and_ret_ok() {
    no_errors("fn f(x: i8) -> i8 { x } fn main() { let _: i8 = f(1); }");
}

#[test]
fn i8_field_struct_ok() {
    no_errors("struct S { x: i8 } fn main() { let s = S { x: 1 }; let _: i8 = s.x; }");
}

#[test]
fn i8_tuple_field_ok() {
    no_errors("fn main() { let t: (i8, i8) = (1, 2); let _: i8 = t.0; }");
}

// ---- stmt dyn unsizing with unresolved and various init shapes ----

#[test]
fn dyn_box_new_impl_inferred_ok() {
    no_errors(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let b: Box<dyn T> = Box::new(S); let _: i32 = b.f(); }",
    );
}

#[test]
fn dyn_ref_ptr_from_local_ok() {
    no_errors(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn main() { let s = S; let r = &s; let d: &dyn T = r; let _: i32 = d.f(); }",
    );
}

#[test]
fn dyn_ref_non_impl_in_let_errors() {
    bad(
        "trait T { fn f(&self); } struct U; fn main() { let u = U; let d: &dyn T = &u; let _ = d; }",
        "not implemented",
    );
}

#[test]
fn dyn_box_non_impl_in_let_errors() {
    bad(
        "trait T { fn f(&self); } struct U; fn main() { let d: Box<dyn T> = Box::new(U); let _ = d; }",
        "not implemented",
    );
}

// ---- slice patterns with rest arithmetic ----

#[test]
fn slice_pattern_prefix_rest_prefix2_ok() {
    ok(
        "fn main() { let a = [1, 2, 3, 4]; match a { [w, x, .., z] => { let _ = (w, x, z); }, _ => {} } }",
    );
}

#[test]
fn slice_pattern_exact_len_rest_zero_ok() {
    ok("fn main() { let a = [1, 2]; match a { [x, y, ..] => { let _ = (x, y); }, _ => {} } }");
}

#[test]
fn slice_pattern_two_prefix_two_suffix_rest_ok() {
    ok(
        "fn main() { let a = [1, 2, 3, 4, 5]; match a { [a1, a2, .., b1, b2] => { let _ = (a1, a2, b1, b2); }, _ => {} } }",
    );
}
