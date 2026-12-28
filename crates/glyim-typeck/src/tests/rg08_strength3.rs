//! Third round of focused tests targeting surviving mutants in RG-08.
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

// ---- item pass: generic bounds on enum declarations ----

#[test]
fn enum_generic_bound_registers_param_bound() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    enum E<T: Speak> { A(T) }
    fn call<T>(x: T) -> i32 { x.speak() }
    fn main() {}");
}

// ---- item pass: const types pre-registered through nested modules ----

#[test]
fn nested_module_const_type_is_checked() {
    bad(
        r"
        fn main() { let _: bool = a::b::X; }
        mod a { pub mod b { pub const X: i32 = 1; } }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn sibling_module_const_uses_own_module_scope() {
    bad(
        r"
        fn main() { let _: bool = a::X; }
        mod a { pub const X: i32 = 1; }
        mod b { pub const Y: bool = true; }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn sibling_module_const_second_module_type_is_checked() {
    bad(
        r"
        fn main() { let _: i32 = b::Y; }
        mod a { pub const X: i32 = 1; }
        mod b { pub const Y: bool = true; }",
        "mismatched types: bool vs i32",
    );
}

// ---- item pass: static types pre-registered ----

#[test]
fn static_type_is_checked() {
    bad(
        "fn main() { let _: bool = S; } static S: i32 = 3;",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn module_static_type_is_checked() {
    bad(
        "fn main() { let _: bool = m::S; } mod m { pub static S: i32 = 3; }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn mutable_static_type_is_checked() {
    bad(
        "fn main() { let _: bool = S; } static mut S: i32 = 3;",
        "mismatched types: i32 vs bool",
    );
}

// ---- item pass: where-clause Fn shape bounds ----

#[test]
fn where_clause_fn_once_bound_callable() {
    ok("fn call<F>(f: F) where F: FnOnce() -> i32 { f() } fn main() {}");
}

#[test]
fn where_clause_fn_bound_callable() {
    ok("fn call<F>(f: F) where F: Fn(i32) -> i32 { f(1) } fn main() {}");
}

// ---- item pass: forward sigs through nested modules ----

#[test]
fn nested_module_fn_declared_after_caller_checked() {
    ok(
        "fn main() { let _: i32 = inner::later(1); } mod inner { pub fn later(x: i32) -> i32 { x } }",
    );
}

#[test]
fn nested_module_fn_return_type_is_checked() {
    bad(
        "fn main() { let _: bool = inner::later(); } mod inner { pub fn later() -> i32 { 1 } }",
        "mismatched types",
    );
}

#[test]
fn two_nested_module_fns_keep_distinct_types() {
    ok(r"
    fn main() { let _: i32 = inner::a(); let _: bool = inner::b(); }
    mod inner {
        pub fn a() -> i32 { 1 }
        pub fn b() -> bool { true }
    }");
}

// ---- item pass: nested functions inside a body ----

#[test]
fn recursive_nested_fn_compiles() {
    ok("fn main() { fn rec(n: i32) -> i32 { if n > 0 { rec(n) } else { 0 } } let _ = rec(1); }");
}

#[test]
fn sibling_nested_fns_keep_distinct_sigs() {
    ok(r"
    fn main() {
        fn a() -> i32 { 1 }
        fn b() -> bool { true }
        let _: i32 = a();
        let _: bool = b();
    }");
}

#[test]
fn nested_fn_sig_is_checked() {
    bad(
        "fn main() { fn inner() -> i32 { 1 } let _: bool = inner(); }",
        "mismatched types",
    );
}

// ---- item pass: impl methods pre-allocated before bodies ----

#[test]
fn later_impl_method_type_is_checked() {
    bad(
        "struct S; fn main() { let _: bool = S::make(); } impl S { fn make() -> i32 { 1 } }",
        "mismatched types",
    );
}

#[test]
fn two_later_impls_keep_distinct_sigs() {
    ok(r"
    struct A;
    struct B;
    fn main() { let _: i32 = A::a(); let _: bool = B::b(); }
    impl A { fn a() -> i32 { 1 } }
    impl B { fn b() -> bool { true } }");
}

#[test]
fn lated_impl_method_argument_type_is_checked() {
    bad(
        "struct S; fn main() { S::take(true); } impl S { fn take(x: i32) {} }",
        "mismatched types",
    );
}

#[test]
fn impl_method_in_module_is_resolved() {
    ok(r"
    fn main() { let _: i32 = m::S::make(); }
    mod m {
        pub struct S;
        impl S { fn make() -> i32 { 1 } }
    }");
}

// ---- item pass: trait and impl generic bounds ----

#[test]
fn trait_default_method_calls_self_method() {
    ok(r"
    trait T {
        fn base(&self) -> i32;
        fn dbl(&self) -> i32 { self.base() + self.base() }
    }
    struct S;
    impl T for S { fn base(&self) -> i32 { 1 } }
    fn main() { let s = S; let _ = s.dbl(); }");
}

#[test]
fn impl_method_generic_bound_resolves_method() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct D;
    impl Speak for D { fn speak(&self) -> i32 { 1 } }
    struct S;
    impl S { fn call<T: Speak>(x: T) -> i32 { x.speak() } }
    fn main() { let _ = S::call(D); }");
}

#[test]
fn trait_generic_bound_registers_default_method_bound() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct D;
    impl Speak for D { fn speak(&self) -> i32 { 1 } }
    trait Caller<T: Speak> { fn call(&self, x: T) -> i32 { x.speak() } }
    fn main() {}");
}

// ---- item pass: unbound explicit lifetimes are rejected ----

#[test]
fn unbound_lifetime_in_fn_param_errors() {
    bad(
        "fn f(x: &'a i32) {} fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_fn_return_errors() {
    bad(
        "fn f() -> &'a i32 { 0 } fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_struct_field_errors() {
    bad(
        "struct S { x: &'a i32 } fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_enum_field_errors() {
    bad(
        "enum E { A(&'a i32) } fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_type_alias_errors() {
    bad(
        "type P = &'a i32; fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_trait_method_errors() {
    bad(
        "trait T { fn m(x: &'a i32); } fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_impl_method_errors() {
    bad(
        "struct S; impl S { fn m(x: &'a i32) {} } fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn unbound_lifetime_in_where_clause_errors() {
    bad(
        "fn f() where &'a i32: Clone {} fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn static_lifetime_is_bound() {
    ok("fn f(x: &'static i32) {} fn main() {}");
}

// ---- where clause Fn-shape signature comparison ----

#[test]
fn where_clause_fn_shape_matching_ok() {
    ok("fn f() where fn(i32) -> i32: Fn(i32) -> i32 {} fn main() {}");
}

#[test]
fn where_clause_fn_shape_input_mismatch_errors() {
    bad(
        "fn f() where fn(i32) -> i32: Fn(bool) -> i32 {} fn main() {}",
        "function signature does not satisfy the bound",
    );
}

#[test]
fn where_clause_fn_shape_output_mismatch_errors() {
    bad(
        "fn f() where fn(i32) -> i32: Fn(i32) -> bool {} fn main() {}",
        "function signature does not satisfy the bound",
    );
}

#[test]
fn where_clause_higher_ranked_fn_shape_mismatch_errors() {
    bad(
        "fn f() where fn(i32) -> i32: for<'a> Fn(&'a i32) -> i32 {} fn main() {}",
        "function signature does not satisfy the higher-ranked bound",
    );
}

// ---- abi mapping ----

#[test]
fn abi_from_name_maps_known_names() {
    let ctx = glyim_type::TyCtxMut::new(glyim_core::Interner::default());
    let c_name = ctx.resolver().intern("C");
    let lower_c_name = ctx.resolver().intern("c");
    let system_name = ctx.resolver().intern("system");
    let other_name = ctx.resolver().intern("sysv");
    assert_eq!(
        crate::abi_from_name(None, &ctx),
        glyim_core::primitives::Abi::Glyim
    );
    assert_eq!(
        crate::abi_from_name(Some(c_name), &ctx),
        glyim_core::primitives::Abi::C
    );
    assert_eq!(
        crate::abi_from_name(Some(lower_c_name), &ctx),
        glyim_core::primitives::Abi::C
    );
    assert_eq!(
        crate::abi_from_name(Some(system_name), &ctx),
        glyim_core::primitives::Abi::System
    );
    assert_eq!(
        crate::abi_from_name(Some(other_name), &ctx),
        glyim_core::primitives::Abi::Glyim
    );
}

// ---- string concatenation operand shapes ----

#[test]
fn string_plus_str_literal_ok() {
    ok("fn main() { let s = String::from(\"a\"); let t = \"b\"; let _ = s + t; }");
}

#[test]
fn string_plus_string_ok() {
    ok("fn main() { let s = String::from(\"a\"); let t = String::from(\"b\"); let _ = s + t; }");
}

#[test]
fn str_literal_plus_string_ok() {
    ok("fn main() { let s = String::from(\"b\"); let _ = \"a\" + s; }");
}

#[test]
fn ref_string_plus_str_ok() {
    ok("fn f(a: &String, b: &str) { let _ = a + b; } fn main() {}");
}

#[test]
fn string_plus_ref_str_errors_as_mismatch() {
    bad(
        "fn f(a: String, b: &str) { let _ = a + b; } fn main() {}",
        "mismatched types: Adt1050 vs &str",
    );
}

#[test]
fn ref_str_plus_string_errors_as_mismatch() {
    bad(
        "fn f(a: &str, b: String) { let _ = a + b; } fn main() {}",
        "mismatched types: &str vs Adt1050",
    );
}

#[test]
fn integer_plus_string_errors() {
    bad(
        "fn main() { let s = String::from(\"a\"); let _ = 1 + s; }",
        "mismatched types",
    );
}

// ---- call argument unification paths ----

#[test]
fn concrete_fn_call_with_literal_pins_arg() {
    ok("fn takes_i32(x: i32) -> i32 { x } fn main() { let _: i32 = takes_i32(1); }");
}

#[test]
fn concrete_fn_call_with_wrong_literal_type_errors() {
    bad(
        "fn takes_i32(x: i32) -> i32 { x } fn main() { let _ = takes_i32(true); }",
        "mismatched types",
    );
}

#[test]
fn fn_call_with_infer_adt_argument_pins_formal() {
    ok(r"
    fn takes(r: Result<usize, i32>) -> i32 { 0 }
    fn main() { let _ = takes(Result::Ok(0)); }");
}

#[test]
fn fn_call_with_wrong_arity_errors() {
    bad(
        "fn f(x: i32) {} fn main() { f(1, 2); }",
        "takes 1 argument(s) but 2 were supplied",
    );
}

#[test]
fn closure_call_with_wrong_arity_errors() {
    bad(
        "fn main() { let f = |x: i32| x; let _ = f(1, 2); }",
        "argument",
    );
}

#[test]
fn fn_trait_bound_call_with_arg_works() {
    ok("fn call<F: Fn(i32) -> i32>(f: F) -> i32 { f(1) } fn main() {}");
}

#[test]
fn fn_trait_bound_call_with_wrong_arg_errors() {
    bad(
        "fn call<F: Fn(i32) -> i32>(f: F) -> i32 { f(true) } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn generic_fn_call_return_ty_pins_from_annotation() {
    bad(
        "fn id<T>(x: T) -> T { x } fn main() { let _: bool = id(1); }",
        "mismatched types",
    );
}

#[test]
fn fn_pointer_called_with_correct_args_ok() {
    ok(
        "fn add(x: i32, y: i32) -> i32 { x + y } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(1, 2); }",
    );
}

#[test]
fn fn_pointer_called_with_wrong_arg_type_errors() {
    bad(
        "fn add(x: i32, y: i32) -> i32 { x + y } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(true, 2); }",
        "mismatched types",
    );
}

#[test]
fn fn_pointer_called_with_wrong_arity_errors() {
    bad(
        "fn add(x: i32, y: i32) -> i32 { x + y } fn main() { let f: fn(i32, i32) -> i32 = add; let _ = f(1); }",
        "function pointer expects 2 arguments, got 1",
    );
}

// ---- statement paths: dyn unsizing and deferred lets ----

#[test]
fn ref_dyn_unsizing_missing_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct S; fn main() { let _: &dyn T = &S; }",
        "mismatched types: trait `T` is not implemented for `",
    );
}

#[test]
fn ref_dyn_unsizing_with_impl_ok() {
    ok(r"
    trait T { fn f(&self); }
    struct S;
    impl T for S { fn f(&self) {} }
    fn main() { let _: &dyn T = &S; }");
}

#[test]
fn box_dyn_unsizing_missing_impl_errors() {
    bad(
        "trait T { fn f(&self); } struct S; fn main() { let _: Box<dyn T> = Box::new(S); }",
        "mismatched types: trait `T` is not implemented for `",
    );
}

#[test]
fn box_dyn_unsizing_with_impl_ok() {
    ok(r"
    trait T { fn f(&self); }
    struct S;
    impl T for S { fn f(&self) {} }
    fn main() { let _: Box<dyn T> = Box::new(S); }");
}

#[test]
fn deferred_let_initialized_by_assignment_ok() {
    ok("fn main() { let mut x: i32; x = 1; let _ = x; }");
}

#[test]
fn deferred_let_untyped_initialized_ok() {
    ok("fn main() { let mut x; x = 1; let _ = x; }");
}

#[test]
fn let_annotation_type_mismatch_errors() {
    bad(
        "fn main() { let x: i32 = true; let _ = x; }",
        "mismatched types: bool vs i32",
    );
}

// ---- trait-path call forms ----

#[test]
fn param_bound_associated_function_call_ok() {
    ok(r#"
    trait Parse { fn parse(s: &str) -> Self; }
    struct N;
    impl Parse for N { fn parse(s: &str) -> N { N } }
    fn make<T: Parse>(s: &str) -> T { T::parse(s) }
    fn main() { let _: N = make("x"); }"#);
}

#[test]
fn explicit_trait_method_path_call_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S;
    impl T for S { fn f(&self) -> i32 { 1 } }
    fn main() { let s = S; let _: i32 = T::f(&s); }");
}

#[test]
fn method_from_unimplemented_trait_reports_trait_name() {
    bad(
        "trait T { fn f(&self); } struct S; fn main() { let s = S; let _ = s.f(); }",
        "trait `T` is not implemented for",
    );
}

// ---- indexing string/str and String coercion ----

#[test]
fn str_slice_index_ok() {
    ok("fn f(s: &str) { let _: u8 = s[0]; } fn main() {}");
}

#[test]
fn string_adt_index_errors() {
    bad(
        "fn main() { let s = String::from(\"a\"); let _: u8 = s[0]; }",
        "indexing operation requires array, slice, Vec, or str type",
    );
}

#[test]
fn array_index_wrong_elem_type_errors() {
    bad(
        "fn main() { let a = [1, 2]; let _: bool = a[0]; }",
        "mismatched types",
    );
}

#[test]
fn struct_field_string_literal_coerces_ok() {
    ok("struct S { x: String } fn main() { let _ = S { x: \"a\" }; }");
}

#[test]
fn assignment_type_mismatch_errors() {
    bad(
        "fn main() { let mut x = 1; x = true; let _ = x; }",
        "mismatched types",
    );
}

#[test]
fn reference_expression_ok() {
    ok("fn main() { let x = 1; let r: &i32 = &x; let _ = r; }");
}

#[test]
fn closure_with_annotated_reference_param_ok() {
    ok("fn main() { let f = |x: &i32| *x; let n = 1; let _ = f(&n); }");
}

#[test]
fn closure_with_unannotated_param_ok() {
    ok("fn main() { let f = |x| x + 1; let _ = f(1); }");
}

#[test]
fn sibling_module_functions_keep_distinct_types() {
    ok(r"
    fn main() { let _: i32 = a::a(); let _: bool = b::b(); }
    mod a { pub fn a() -> i32 { 1 } }
    mod b { pub fn b() -> bool { true } }");
}

#[test]
fn sibling_module_function_type_is_checked() {
    bad(
        r"
        fn main() { let _: bool = a::a(); }
        mod a { pub fn a() -> i32 { 1 } }
        mod b { pub fn b() -> bool { true } }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn impl_method_where_clause_unknown_trait_errors() {
    bad(
        "struct S; impl S { fn f() where i32: Nope {} } fn main() {}",
        "unresolved trait `Nope` in where clause",
    );
}

#[test]
fn unbound_lifetime_in_generic_param_bound_errors() {
    bad(
        "fn f<T: Into<&'a i32>>() {} fn main() {}",
        "lifetime `'a` is not bound by any enclosing `for<...>` binder",
    );
}

#[test]
fn multiple_top_level_statements_keep_types() {
    bad(
        r"
        const A: i32 = 1;
        const B: bool = true;
        static C: i32 = 3;
        fn main() { let _: bool = A; let _: i32 = C; }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn both_const_types_are_checked() {
    bad(
        r"
        const A: i32 = 1;
        const B: bool = true;
        fn main() { let _: i32 = B; }",
        "mismatched types: bool vs i32",
    );
}

#[test]
fn string_concat_helper_path_is_type_checked() {
    ok(r#"
    fn __glyim_str_concat(a: String, b: &str) -> String { a }
    fn main() {
        let s = String::from("a");
        let _: String = s + "b";
        let _: i32 = 1 + 2;
    }"#);
}

#[test]
fn string_concat_helper_binds_result_type() {
    bad(
        r#"
        fn __glyim_str_concat(a: String, b: &str) -> String { a }
        fn main() { let s = String::from("a"); let _: i32 = s + "b"; }"#,
        "mismatched types",
    );
}

#[test]
fn integer_addition_uses_numeric_path_when_helper_exists() {
    bad(
        r"
        fn __glyim_str_concat(a: String, b: &str) -> String { a }
        fn main() { let _: bool = 1 + 2; }",
        "mismatched types",
    );
}

// ---- nested block statement checking ----

#[test]
fn nested_block_let_tail_value_ok() {
    ok("fn main() { let x = { let y = 1; y }; let _: i32 = x; }");
}

#[test]
fn nested_block_let_tail_type_mismatch_errors() {
    bad(
        "fn main() { let x = { let y = 1; y }; let _: bool = x; }",
        "mismatched types",
    );
}

#[test]
fn nested_block_let_annotation_error_is_reported() {
    bad(
        "fn main() { { let x: i32 = true; let _ = x; } }",
        "mismatched types",
    );
}

#[test]
fn nested_block_wrong_tail_for_return_type_errors() {
    bad(
        "fn f() -> i32 { { true } } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn nested_block_assignment_type_mismatch_errors() {
    bad(
        "fn main() { { let mut x = 1; x = true; let _ = x; } }",
        "mismatched types",
    );
}

#[test]
fn nested_block_return_is_valid() {
    ok("fn f() -> i32 { { return 1; } } fn main() {}");
}

#[test]
fn if_body_let_annotation_error_is_reported() {
    bad(
        "fn main() { if true { let x: i32 = true; let _ = x; } }",
        "mismatched types",
    );
}

#[test]
fn function_missing_tail_return_errors() {
    bad(
        "fn f() -> i32 { let x = 1; let _ = x; } fn main() {}",
        "mismatched types",
    );
}

#[test]
fn block_tail_with_unit_returning_fn_ok() {
    ok("fn f() { let _ = 1; } fn main() {}");
}

// ---- path resolution: Self, aliases, qualified paths ----

#[test]
fn impl_self_return_type_ok() {
    ok(r"
    struct S { x: i32 }
    impl S { fn new() -> Self { S { x: 1 } } }
    fn main() { let s = S::new(); let _: i32 = s.x; }");
}

#[test]
fn type_alias_path_resolves_ok() {
    ok("struct S { x: i32 } type A = S; fn main() { let s = A { x: 1 }; let _: i32 = s.x; }");
}

#[test]
fn module_type_path_ok() {
    ok(
        "fn main() { let s = m::S { x: 1 }; let _: i32 = s.x; } mod m { pub struct S { pub x: i32 } }",
    );
}

#[test]
fn self_path_in_trait_default_method_ok() {
    ok(r"
    trait T { fn make() -> Self; }
    fn main() {}");
}

// ---- casts, indexing receivers, fn pointer shapes ----

#[test]
fn numeric_and_char_casts_ok() {
    ok(
        "fn main() { let _ = 1 as f64; let _ = 1.0 as i32; let _ = 'a' as u32; let _ = true as i32; let x = 1; let p: *const i32 = &x; let _ = p as usize; }",
    );
}

#[test]
fn bool_as_char_is_invalid() {
    bad("fn main() { let _ = true as char; }", "invalid cast");
}

#[test]
fn float_as_bool_is_invalid() {
    bad("fn main() { let _ = 1.0 as bool; }", "invalid cast");
}

#[test]
fn indexing_through_vec_reference_ok() {
    ok("fn f(v: &Vec<i32>) -> i32 { v[0] } fn main() {}");
}

#[test]
fn indexing_through_mut_vec_reference_ok() {
    ok("fn f(v: &mut Vec<i32>) -> i32 { v[0] } fn main() {}");
}

#[test]
fn indexing_through_mut_slice_reference_ok() {
    ok("fn f(s: &mut [i32]) -> i32 { s[0] } fn main() {}");
}

#[test]
fn indexing_through_string_reference_errors() {
    bad(
        "fn f(s: &String) -> u8 { s[0] } fn main() {}",
        "indexing operation requires array, slice, Vec, or str type",
    );
}

#[test]
fn fn_pointer_with_ref_params_ok() {
    ok("fn f(g: fn(&i32) -> i32) {} fn main() {}");
}

#[test]
fn fn_pointer_with_ref_return_ok() {
    ok("fn f(g: fn(&i32) -> &i32) {} fn main() {}");
}

#[test]
fn fn_pointer_returning_tuple_ok() {
    ok("fn f(g: fn(i32) -> (i32, bool)) {} fn main() {}");
}

#[test]
fn fn_pointer_used_in_call_ok() {
    ok("fn id(x: i32) -> i32 { x } fn main() { let f: fn(i32) -> i32 = id; let _ = f(1); }");
}

#[test]
fn closure_multi_param_ok() {
    ok("fn main() { let f = |a: i32, b: i32| a + b; let _ = f(1, 2); }");
}

#[test]
fn closure_captures_by_reference_ok() {
    ok("fn main() { let x = 1; let f = || x + 1; let _ = f(); }");
}

#[test]
fn closure_move_capture_ok() {
    ok("fn main() { let x = 1; let f = move || x + 1; let _ = f(); }");
}

#[test]
fn closure_mutating_capture_ok() {
    ok("fn main() { let mut x = 1; let mut f = || { x = 2; }; f(); }");
}

// ---- binary/unary operator coverage ----

#[test]
fn integer_arithmetic_and_bitwise_ops_ok() {
    ok(
        "fn main() { let a: i32 = 6; let b: i32 = 3; let _ = a + b; let _ = a - b; let _ = a * b; let _ = a / b; let _ = a % b; let _ = a & b; let _ = a | b; let _ = a ^ b; let _ = a << b; let _ = a >> b; }",
    );
}

#[test]
fn unsigned_bitwise_ops_ok() {
    ok(
        "fn main() { let a: u8 = 6; let b: u8 = 3; let _ = a & b; let _ = a | b; let _ = a ^ b; let _ = a << b; let _ = a >> b; }",
    );
}

#[test]
fn float_arithmetic_comparison_ops_ok() {
    ok(
        "fn main() { let a: f64 = 1.0; let b: f64 = 2.0; let _ = a + b; let _ = a - b; let _ = a * b; let _ = a / b; let _ = a < b; let _ = a > b; let _ = a <= b; let _ = a >= b; let _ = a == b; let _ = a != b; }",
    );
}

#[test]
fn bool_logic_ops_ok() {
    ok(
        "fn main() { let a = true; let b = false; let _ = a && b; let _ = a || b; let _ = a == b; let _ = a != b; }",
    );
}

#[test]
fn char_comparison_ops_ok() {
    ok(
        "fn main() { let a = 'a'; let b = 'b'; let _ = a < b; let _ = a > b; let _ = a <= b; let _ = a >= b; let _ = a == b; let _ = a != b; }",
    );
}

#[test]
fn unary_neg_not_deref_ok() {
    ok(
        "fn main() { let x: i32 = 1; let _ = -x; let b = true; let _ = !b; let y = 2; let r: &i32 = &y; let _ = *r; }",
    );
}

#[test]
fn integer_shift_type_error_errors() {
    bad(
        "fn main() { let a: i32 = 1; let _ = a << true; }",
        "mismatched types",
    );
}

#[test]
fn raw_pointer_deref_ok() {
    ok("fn main() { let x = 1; let p: *const i32 = &x; let _ = *p; }");
}

#[test]
fn unary_neg_string_errors() {
    bad(
        "fn main() { let s = \"a\"; let _ = -s; }",
        "cannot apply unary negation to non-numeric type",
    );
}

#[test]
fn unary_not_string_errors() {
    bad(
        "fn main() { let s = \"a\"; let _ = !s; }",
        "cannot apply unary not to non-bool/non-int type",
    );
}

#[test]
fn deref_integer_errors() {
    bad(
        "fn main() { let x = 1; let _ = *x; }",
        "cannot dereference non-pointer type",
    );
}
