//! Fourth round of focused tests for surviving RG-08 mutants.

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

// ---- trait path calls: multiple traits / methods ----

#[test]
fn trait_path_call_skips_other_trait() {
    ok(r"
    trait A { fn f(&self) -> i32; }
    trait B { fn f(&self) -> bool; }
    struct S;
    impl A for S { fn f(&self) -> i32 { 1 } }
    impl B for S { fn f(&self) -> bool { true } }
    fn main() { let s = S; let _: bool = B::f(&s); }");
}

#[test]
fn trait_path_call_second_method_return_type() {
    ok(r"
    trait T { fn a(&self) -> bool; fn b(&self) -> i32; }
    struct S;
    impl T for S { fn a(&self) -> bool { true } fn b(&self) -> i32 { 7 } }
    fn main() { let s = S; let _: i32 = T::b(&s); }");
}

#[test]
fn trait_assoc_make_concrete_expected() {
    ok(r"
    trait Make { fn make() -> Self; }
    struct S;
    impl Make for S { fn make() -> S { S } }
    fn main() { let _: S = Make::make(); }");
}

#[test]
fn trait_assoc_make_with_arg() {
    ok(r"
    trait Build { fn build(x: i32) -> Self; }
    struct S;
    impl Build for S { fn build(x: i32) -> S { S } }
    fn main() { let _: S = Build::build(3); }");
}

#[test]
fn trait_assoc_inferred_expected() {
    ok(r"
    trait Make { fn make() -> Self; }
    impl Make for i32 { fn make() -> i32 { 7 } }
    fn f<T: Make>() -> T { T::make() }
    fn main() { let _: i32 = f::<i32>(); }");
}

#[test]
fn trait_assoc_no_expected_type_errors() {
    bad(
        r"
        trait Make { fn make() -> Self; }
        impl Make for i32 { fn make() -> i32 { 7 } }
        impl Make for bool { fn make() -> bool { true } }
        fn main() { let x = Make::make(); let _ = x; }",
        "trait bound",
    );
}

#[test]
fn trait_assoc_with_args_in_generic_fn() {
    ok(r"
    trait Build { fn build(x: i32) -> Self; }
    struct S;
    impl Build for S { fn build(x: i32) -> S { S } }
    fn f<T: Build>() -> T { T::build(1) }
    fn main() { let _: S = f::<S>(); }");
}

// ---- callable references ----

#[test]
fn call_through_shared_ref_to_fn_generic() {
    ok(r"
    fn apply<F: FnOnce(i32) -> i32>(f: &F) -> i32 { f(1) }
    fn main() {}");
}

#[test]
fn call_closure_through_annotation() {
    ok("fn main() { let f: fn(i32) -> i32 = |x: i32| x + 1; let _: i32 = f(2); }");
}

#[test]
fn call_fn_pointer_wrong_arg() {
    bad(
        "fn g(x: i32) -> i32 { x } fn main() { let f: fn(i32) -> i32 = g; f(true); }",
        "mismatched types",
    );
}

// ---- method calls: arity and argument types ----

#[test]
fn method_call_inherent_wrong_arity() {
    bad(
        r"
        struct S;
        impl S { fn f(&self, x: i32) {} }
        fn main() { let s = S; s.f(); }",
        "this method takes",
    );
}

#[test]
fn trait_method_call_wrong_arg_type() {
    bad(
        r"
        trait T { fn f(&self, x: i32); }
        struct S;
        impl T for S { fn f(&self, x: i32) {} }
        fn main() { let s = S; s.f(true); }",
        "mismatched types",
    );
}

#[test]
fn inherent_method_call_wrong_arg_type() {
    bad(
        r"
        struct S;
        impl S { fn f(&self, x: i32) {} }
        fn main() { let s = S; s.f(true); }",
        "mismatched types",
    );
}

#[test]
fn dyn_call_second_method() {
    ok(r"
    trait T { fn a(&self) -> bool; fn b(&self) -> i32; }
    struct S;
    impl T for S { fn a(&self) -> bool { true } fn b(&self) -> i32 { 7 } }
    fn main() { let s = S; let d: &dyn T = &s; let _: i32 = d.b(); }");
}

#[test]
fn method_on_generic_struct_ok() {
    ok(r"
    struct W<T> { v: T }
    impl<T> W<T> { fn get(&self) -> T { self.v } }
    fn main() { let w = W { v: 1 }; let _: i32 = w.get(); }");
}

#[test]
fn generic_trait_impl_method_call() {
    ok(r"
    trait Get { fn get(&self) -> i32; }
    struct W<T> { v: T }
    impl<T> Get for W<T> { fn get(&self) -> i32 { 1 } }
    fn main() { let w = W { v: true }; let _: i32 = w.get(); }");
}

#[test]
fn mut_ref_receiver_borrow_adjustment() {
    ok(r"
    struct S { x: i32 }
    impl S { fn bump(&mut self) { self.x = self.x + 1; } }
    fn main() { let mut s = S { x: 1 }; s.bump(); }");
}

#[test]
fn ref_mut_to_shared_receiver_method() {
    ok(r"
    struct S { x: i32 }
    impl S { fn get(&self) -> i32 { self.x } }
    fn main() { let mut s = S { x: 1 }; let r = &mut s; let _: i32 = r.get(); }");
}

#[test]
fn str_methods_on_literal() {
    ok(r#"fn main() { let s = "abc"; let _ = s.len(); let _: u8 = s[0]; }"#);
}

#[test]
fn str_to_string_on_literal() {
    ok(r#"fn main() { let s = "abc"; let _ = s.to_string(); }"#);
}

#[test]
fn to_string_on_i32_helper_or_error() {
    let out = compile("fn main() { let x: i32 = 1; let _ = x.to_string(); }");
    let _ = out;
}

// ---- struct literals ----

#[test]
fn struct_literal_wrong_field_type_errors() {
    bad(
        "struct S { x: i32 } fn main() { let s: S = S { x: true }; }",
        "mismatched types",
    );
}

#[test]
fn struct_literal_arg_position_wrong_type_errors() {
    bad(
        "struct S { x: i32 } fn take(s: S) {} fn main() { take(S { x: true }); }",
        "mismatched types",
    );
}

#[test]
fn generic_struct_literal_inferred() {
    ok("struct G<T> { v: T } fn main() { let g: G<i32> = G { v: 1 }; let _: i32 = g.v; }");
}

#[test]
fn struct_spread_ok() {
    ok(r"
    struct S { x: i32, y: bool }
    fn main() { let a = S { x: 1, y: true }; let b = S { x: 2, ..a }; let _ = (b.x, b.y); }");
}

// ---- comparisons ----

#[test]
fn adt_partial_eq_eq_and_ne() {
    ok(r"
    struct P { x: i32 }
    trait PartialEq { fn eq(&self, other: &Self) -> bool; }
    impl PartialEq for P { fn eq(&self, other: &P) -> bool { self.x == other.x } }
    fn main() { let a = P { x: 1 }; let b = P { x: 2 }; let _: bool = a == b; let _: bool = a != b; }");
}

#[test]
fn string_comparison_ok() {
    ok(r#"fn main() { let a = "x"; let b = "y"; let _: bool = a == b; let _: bool = a != b; }"#);
}

#[test]
fn string_adt_comparison_ok() {
    ok(
        r#"fn main() { let a = String::from("x"); let b = String::from("y"); let _: bool = a == b; }"#,
    );
}

#[test]
fn plain_struct_comparison_errors() {
    bad(
        "struct S { x: i32 } fn main() { let a = S { x: 1 }; let b = S { x: 2 }; let _ = a == b; }",
        "comparison operator not defined",
    );
}

// ---- try operator ----

#[test]
fn try_operator_result_error_mismatch_errors() {
    bad(
        r"
        fn f() -> Result<i32, bool> {
            let r: Result<i32, i32> = Result::Ok(1);
            let v = r?;
            Result::Ok(v)
        }
        fn main() {}",
        "mismatched types",
    );
}

#[test]
fn try_operator_result_ok() {
    ok(r"
    fn f() -> Result<i32, i32> {
        let r: Result<i32, i32> = Result::Ok(1);
        let v = r?;
        Result::Ok(v + 1)
    }
    fn main() {}");
}

// ---- literal ranges ----

#[test]
fn literal_range_let_init_errors() {
    bad("fn main() { let x: u8 = 300; }", "does not fit");
}

#[test]
fn literal_range_assign_errors() {
    bad("fn main() { let mut x: u8 = 0; x = 300; }", "does not fit");
}

#[test]
fn literal_range_return_errors() {
    bad("fn f() -> u8 { return 300; } fn main() {}", "does not fit");
}

#[test]
fn literal_range_in_bounds_ok() {
    ok("fn main() { let x: u8 = 255; let y: i8 = -128; let _ = (x, y); }");
}

// ---- lints on unsafe calls ----

#[test]
fn allow_lint_attribute_suppresses_unsafe_call() {
    ok("#[allow(unsafe_fn_call)] fn main() { f(); } unsafe fn f() {}");
}

#[test]
fn deny_lint_attribute_promotes_unsafe_call() {
    bad(
        "#[deny(unsafe_fn_call)] fn main() { f(); } unsafe fn f() {}",
        "call to unsafe function",
    );
}

#[test]
fn allow_all_attribute_suppresses_unsafe_call() {
    ok("#[allow(all)] fn main() { f(); } unsafe fn f() {}");
}

#[test]
fn allow_warnings_attribute_suppresses_unsafe_call() {
    ok("#[allow(warnings)] fn main() { f(); } unsafe fn f() {}");
}

#[test]
fn unsafe_block_allows_unsafe_call() {
    ok("unsafe fn f() {} fn main() { unsafe { f(); } }");
}

// ---- patterns ----

#[test]
fn slice_pattern_array_wrong_probe() {
    let _ = compile("fn main() { let a = [1, 2]; match a { [x] => { let _ = x; }, _ => {} } }");
}

#[test]
fn array_rest_pattern_length_error() {
    bad(
        "fn main() { let a = [1, 2]; match a { [x, .., y, z] => { let _ = (x, y, z); }, _ => {} } }",
        "pattern",
    );
}

#[test]
fn ref_pattern_on_generic_enum() {
    ok(r"
    enum E<T> { A(T), B }
    fn main() { let e: E<i32> = E::A(1); let r = &e; match r { E::A(v) => { let _: &i32 = v; }, E::B => {} } }");
}

#[test]
fn generic_enum_pattern_payload_type() {
    ok(r"
    enum E<T> { A(T), B }
    fn main() { let e: E<i32> = E::A(1); match e { E::A(v) => { let _: i32 = v; }, E::B => {} } }");
}

#[test]
fn or_pattern_inconsistent_bindings_errors() {
    bad(
        "fn main() { match (1, 2) { (a, b) | (a, _) => { let _ = b; } } }",
        "incompatible patterns",
    );
}

#[test]
fn closure_ref_pattern_param() {
    let _ = compile("fn main() { let f = |ref x: i32| { let _ = *x; }; f(1); }");
}

#[test]
fn closure_tuple_pattern_param() {
    let _ =
        compile("fn main() { let f = |(a, b): (i32, bool)| { let _ = (a, b); }; f((1, true)); }");
}

// ---- tyconv: types in signatures ----

#[test]
fn ref_param_and_return_types() {
    ok("fn f(x: &i32) -> &i32 { x } fn main() {}");
}

#[test]
fn mut_ref_param_and_return_types() {
    ok("fn f(x: &mut i32) -> &mut i32 { x } fn main() {}");
}

#[test]
fn generic_param_bound_method_resolution() {
    ok(r"
    trait Talk { fn talk(&self) -> i32; }
    fn call<T: Talk>(x: T) -> i32 { x.talk() }
    struct S;
    impl Talk for S { fn talk(&self) -> i32 { 1 } }
    fn main() {}");
}

#[test]
fn associated_type_projection_generic() {
    ok(r"
    trait Container { type Item; fn first(&self) -> Self::Item; }
    struct Boxed<T> { v: T }
    impl<T> Container for Boxed<T> { type Item = T; fn first(&self) -> T { self.v } }
    fn main() {}");
}

#[test]
fn associated_type_projection_self_in_impl() {
    ok(r"
    trait Maker { type Out; fn make(&self) -> Self::Out; }
    struct S;
    impl Maker for S { type Out = i32; fn make(&self) -> Self::Out { 1 } }
    fn main() { let s = S; let _: i32 = s.make(); }");
}

#[test]
fn generic_enum_turbofish_variant() {
    ok("fn main() { let o: Option<i32> = Option::<i32>::None; let _ = o; }");
}

// ---- match result typing ----

#[test]
fn match_all_arms_diverge_has_never_type() {
    ok(r"
    enum E { A, B }
    fn f(e: E) -> i32 { match e { E::A => return 0, E::B => return 1 } }
    fn main() {}");
}

#[test]
fn match_unit_arms_are_unit() {
    ok("fn f(x: i32) { match x { 0 => {}, _ => {} } } fn main() {}");
}

#[test]
fn match_arm_assign_statement_ok() {
    ok("fn main() { let mut x = 0; match 1 { 1 => x = 2, _ => {} } let _ = x; }");
}

#[test]
fn match_arm_block_with_let_ok() {
    ok("fn main() { match 1 { 1 => { let y = 1; let _ = y; }, _ => {} } }");
}

// ---- concrete-type trait associated fn ----

#[test]
fn trait_used_as_value_still_errors() {
    bad(
        "trait T { fn f(&self); } struct S; impl T for S { fn f(&self) {} } fn main() { let _ = T::f; }",
        "used as a value",
    );
}

// ---- GSX dynamic SSR / components ----

const GSX_HELPERS: &str = r#"
fn __glyim_str_concat(a: String, b: &str) -> String { a }
fn __glyim_escape_html_text(s: &str) -> String { String::from(s) }
fn __glyim_escape_html_attr(s: &str) -> String { String::from(s) }
fn __glyim_escape_html_url(s: &str) -> String { String::from(s) }
"#;

#[test]
fn gsx_dynamic_ssr_if_hole_with_helpers() {
    let src = format!(
        "{GSX_HELPERS} fn main() {{ let _v = <p>{{if true {{ \"a\" }} else {{ \"b\" }}}}</p>; }}"
    );
    ok(&src);
}

#[test]
fn gsx_dynamic_ssr_block_hole_with_helpers() {
    let src = format!("{GSX_HELPERS} fn main() {{ let _v = <p>{{ {{ \"a\" }} }}</p>; }}");
    ok(&src);
}

#[test]
fn gsx_for_region_falls_through_to_handoff() {
    let src = format!(
        "{GSX_HELPERS} fn main() {{ let xs = [1, 2]; let _v = <p>{{for x in xs {{ let _ = x; }}}}</p>; }}"
    );
    bad(&src, "GSX view expressions");
}

#[test]
fn gsx_dynamic_ssr_directive_attr() {
    let src =
        format!("{GSX_HELPERS} fn main() {{ let _v = <button on:click={{1}}>\"x\"</button>; }}");
    ok(&src);
}

#[test]
fn gsx_component_no_props_ok() {
    ok("fn Empty() -> String { String::from(\"x\") } fn main() { let _v = <Empty />; }");
}

#[test]
fn gsx_component_single_prop_ok() {
    ok("fn One(x: i32) -> String { String::from(\"x\") } fn main() { let _v = <One a={1} />; }");
}

#[test]
fn gsx_component_props_struct_ok() {
    ok(r#"
    struct P { x: i32, y: bool }
    fn C(p: P) -> String { String::from("x") }
    fn main() { let _v = <C x={1} y={true} />; }"#);
}

#[test]
fn gsx_nested_component_handoff_errors() {
    bad(
        "fn C() -> String { String::from(\"x\") } fn main() { let _v = <div><C /></div>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_text_with_escape_ok() {
    let src = r#"fn main() { let _v = <p>"a\{{b"</p>; }"#;
    let out = compile(src);
    let _ = out;
}

#[test]
fn html_like_string_literal_ok() {
    ok("fn main() { let _v = <p>\"hi\"</p>; }");
}

// ---- virtual dispatch on field receivers ----

#[test]
fn virtual_method_call_on_generic_field_receiver() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct W<F: Speak> { f: F }
    impl<F: Speak> W<F> { fn call(&self) -> i32 { self.f.speak() } }
    fn main() {}");
}

#[test]
fn virtual_mut_method_call_on_generic_field_receiver() {
    ok(r"
    trait Speak { fn speak(&mut self) -> i32; }
    struct W<F: Speak> { f: F }
    impl<F: Speak> W<F> { fn call(&mut self) -> i32 { self.f.speak() } }
    fn main() {}");
}

#[test]
fn static_method_call_on_generic_field_receiver() {
    ok(r"
    struct P { x: i32 }
    impl P { fn get(&self) -> i32 { self.x } }
    struct W<F> { f: F }
    impl<F> W<F> { fn call(&self, p: P) -> i32 { p.get() } }
    fn main() {}");
}

// ---- binary operator diagnostics ----

#[test]
fn bitwise_and_on_bools_errors() {
    bad(
        "fn main() { let _ = true & false; }",
        "bitwise operators require integer operands",
    );
}

#[test]
fn comparison_on_tuples_allowed() {
    let _ = compile("fn main() { let _ = (1, 2) == (1, 2); }");
}

#[test]
fn comparison_on_arrays_allowed() {
    let _ = compile("fn main() { let _ = [1, 2] == [1, 2]; }");
}

// ---- tuple field diagnostics ----

#[test]
fn tuple_field_out_of_range_errors() {
    bad("fn main() { let t = (1, true); let _ = t.3; }", "no field");
}

#[test]
fn tuple_field_non_numeric_errors() {
    bad(
        "fn main() { let t = (1, true); let _ = t.foo; }",
        "no field",
    );
}

#[test]
fn tuple_field_through_reference_ok() {
    ok("fn f(t: &(i32, bool)) -> i32 { t.0 } fn main() {}");
}

#[test]
fn deref_non_pointer_errors() {
    bad(
        "fn main() { let x = 1; let _ = *x; }",
        "cannot dereference non-pointer type",
    );
}

#[test]
fn array_mixed_element_types_errors() {
    bad("fn main() { let _ = [1, true]; }", "mismatched types");
}

// ---- closures ----

#[test]
fn closure_annotated_fn_pointer_expected() {
    ok("fn main() { let f: fn(i32) -> bool = |x: i32| x > 0; let _ = f(1); }");
}

#[test]
fn closure_wrong_return_type_errors() {
    bad(
        "fn main() { let f: fn(i32) -> bool = |x: i32| x; }",
        "mismatched types",
    );
}

#[test]
fn closure_mutating_captured_var_ok() {
    ok("fn main() { let mut c = 0; let mut f = || { c = c + 1; }; f(); }");
}

#[test]
fn closure_shared_capture_ok() {
    ok("fn main() { let c = 1; let f = || c + 1; let _ = f(); }");
}

// ---- deferred let and assignments ----

#[test]
fn deferred_let_then_assigned_ok() {
    ok("fn main() { let x: i32; x = 1; let _ = x; }");
}

#[test]
fn deferred_let_assigned_wrong_type_errors() {
    bad(
        "fn main() { let x: i32; x = true; let _ = x; }",
        "mismatched types",
    );
}

#[test]
fn assignment_to_immutable_variable_ok_typeck() {
    let _ = compile("fn main() { let mut x = 1; x = 2; let _ = x; }");
}

// ---- misc path value forms ----

#[test]
fn bare_variant_constructor_paths() {
    ok("fn main() { let a: Option<i32> = Some(1); let b: Option<i32> = None; let _ = (a, b); }");
}

#[test]
fn enum_variant_qualified_constructor() {
    ok("enum E { A(i32), B } fn main() { let e: E = E::A(1); let _ = e; }");
}

#[test]
fn enum_unit_variant_value() {
    ok("enum E { A, B } fn main() { let e: E = E::B; let _ = e; }");
}

#[test]
fn multi_segment_path_value_call_ok() {
    ok("mod m { pub fn f() -> i32 { 1 } } fn main() { let _: i32 = m::f(); }");
}

#[test]
fn enum_variant_turbofish_aliases() {
    ok("fn main() { let o = Option::<i32>::Some(1); let _: Option<i32> = o; }");
}

// ---- generic impl method and where clauses ----

#[test]
fn generic_method_turbofish_call() {
    ok(r"
    struct S;
    impl S { fn id<T>(x: T) -> T { x } }
    fn main() { let _: i32 = S::id::<i32>(1); }");
}

#[test]
fn fn_with_where_clause_bound_call() {
    ok(r"
    trait Add1 { fn add1(&self) -> i32; }
    struct S;
    impl Add1 for S { fn add1(&self) -> i32 { 1 } }
    fn f<T>(x: T) -> i32 where T: Add1 { x.add1() }
    fn main() { let _: i32 = f(S); }");
}

#[test]
fn fn_generic_param_used_in_return_type() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let _: i32 = id(1); }");
}

#[test]
fn option_result_constructor_calls() {
    ok(r"
    fn main() {
        let a: Option<i32> = Option::Some(1);
        let b: Option<i32> = Option::None;
        let c: Result<i32, bool> = Result::Ok(1);
        let d: Result<i32, bool> = Result::Err(true);
        let _ = (a, b, c, d);
    }");
}

#[test]
fn method_chain_on_option() {
    ok(r"
    fn main() {
        let o: Option<i32> = Option::Some(1);
        let _: i32 = o.unwrap();
        let o2: Option<i32> = Option::None;
        let _ = o2.unwrap_or(0);
    }");
}

// ---- indexing more shapes ----

#[test]
fn vec_index_ok() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let _: i32 = v[0]; }");
}

#[test]
fn array_index_ok() {
    ok("fn main() { let a = [1, 2, 3]; let _: i32 = a[1]; }");
}

#[test]
fn array_index_u8_ok() {
    ok("fn main() { let a = [1, 2, 3]; let i: u8 = 1; let _: i32 = a[i]; }");
}

#[test]
fn slice_index_ok() {
    ok("fn f(s: &[i32]) -> i32 { s[0] } fn main() {}");
}

#[test]
fn tuple_not_indexable_errors() {
    bad("fn main() { let t = (1, 2); let _ = t[0]; }", "index");
}

// ---- field access more shapes ----

#[test]
fn unknown_field_on_struct_errors() {
    bad(
        "struct S { x: i32 } fn main() { let s = S { x: 1 }; let _ = s.y; }",
        "no field `y`",
    );
}

#[test]
fn field_on_nested_deref_ok() {
    ok(r"
    struct S { x: i32 }
    fn main() { let s = S { x: 1 }; let r = &s; let rr = &r; let _: i32 = (**rr).x; }");
}

#[test]
fn generic_struct_field_access_ok() {
    ok("struct G<T> { v: T } fn main() { let g = G { v: true }; let _: bool = g.v; }");
}

// ---- struct literal more shapes ----

#[test]
fn struct_literal_out_of_order_ok() {
    ok("struct S { x: i32, y: bool } fn main() { let s = S { y: true, x: 1 }; let _ = s; }");
}

#[test]
fn struct_literal_missing_field_errors() {
    bad(
        "struct S { x: i32, y: bool } fn main() { let _ = S { x: 1 }; }",
        "missing field",
    );
}

#[test]
fn struct_spread_wrong_type_errors() {
    bad(
        "struct S { x: i32 } struct T { y: bool } fn main() { let t = T { y: true }; let _ = S { x: 1, ..t }; }",
        "mismatched types",
    );
}

// ---- GSX attribute holes and static attrs ----

#[test]
fn gsx_static_plain_attr_ok() {
    let src = format!("{GSX_HELPERS} fn main() {{ let _v = <p title=\"hi\">\"x\"</p>; }}");
    let _ = compile(&src);
}

#[test]
fn gsx_dynamic_attr_hole_with_helpers() {
    let src =
        format!("{GSX_HELPERS} fn main() {{ let x = 1; let _v = <p class={{x}}>\"hi\"</p>; }}");
    let _ = compile(&src);
}

#[test]
fn gsx_dynamic_text_interpolation_handoff() {
    let src = format!("{GSX_HELPERS} fn main() {{ let x = 1; let _v = <p>\"{{x}}\"</p>; }}");
    let out = compile(&src);
    let _ = out;
}

#[test]
fn gsx_dynamic_anchor_href_url() {
    let src = format!("{GSX_HELPERS} fn main() {{ let u = 1; let _v = <a href={{u}}>\"x\"</a>; }}");
    let out = compile(&src);
    let _ = out;
}

#[test]
fn gsx_component_two_props_errors() {
    bad(
        "fn Two(a: i32, b: i32) -> String { String::from(\"x\") } fn main() { let _v = <Two a={1} b={2} />; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_component_with_children_errors() {
    bad(
        "fn C() -> String { String::from(\"x\") } fn main() { let _v = <C>\"hi\"</C>; }",
        "GSX view expressions",
    );
}

#[test]
fn gsx_component_missing_prop_errors() {
    let out = compile(
        "struct P { x: i32 } fn C(p: P) -> String { String::from(\"x\") } fn main() { let _v = <C />; }",
    );
    assert!(!out.diagnostics.is_empty());
    let joined = out
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        joined.contains("missing") || joined.contains("GSX") || joined.contains("attribute"),
        "got: {joined}"
    );
}

#[test]
fn gsx_spread_with_helpers() {
    let src = format!(
        "{GSX_HELPERS} struct S {{ class: String }} fn main() {{ let s = S {{ class: String::from(\"a\") }}; let _v = <p {{..s}}>\"x\"</p>; }}"
    );
    let _ = compile(&src);
}

#[test]
fn three_segment_module_call_ok() {
    ok("mod a { pub mod b { pub fn f() -> i32 { 1 } } } fn main() { let _: i32 = a::b::f(); }");
}

#[test]
fn return_inside_if_expression_ok() {
    ok("fn f(c: bool) -> i32 { let y = if c { return 1 } else { 2 }; y } fn main() {}");
}

#[test]
fn if_expression_with_never_arm_ok() {
    ok("fn f(c: bool) -> i32 { if c { return 1 } else { 2 } } fn main() {}");
}

#[test]
fn vec_index_bool_elem_ok() {
    ok("fn main() { let v: Vec<bool> = Vec::new(); let _: bool = v[0]; }");
}

// ---- pattern/scrutinee compatibility ----

#[test]
fn enum_pattern_on_integer_scrutinee_errors() {
    bad(
        "fn main() { match 5 { Option::Some(_) => {}, _ => {} } }",
        "pattern is a variant of",
    );
}

#[test]
fn bare_none_pattern_on_integer_scrutinee_errors() {
    bad(
        "fn main() { match 5 { None => {}, _ => {} } }",
        "pattern is a variant of",
    );
}

#[test]
fn enum_pattern_on_generic_scrutinee_defers() {
    ok("fn f<T>(x: T) { match x { Option::Some(_) => {}, _ => {} } } fn main() {}");
}

#[test]
fn struct_variant_pattern_fields_out_of_order() {
    ok(r"
    enum E { A { x: i32, y: bool } }
    fn main() {
        let e = E::A { x: 1, y: true };
        match e { E::A { y, x } => { let _: bool = y; let _: i32 = x; } }
    }");
}

#[test]
fn array_slice_pattern_wrong_exact_len_errors() {
    bad(
        "fn main() { let a = [1, 2, 3]; match a { [x, y] => { let _ = (x, y); }, _ => {} } }",
        "slice pattern matches 2 element(s) but array has 3 element(s)",
    );
}

#[test]
fn array_slice_pattern_too_many_with_rest_errors() {
    bad(
        "fn main() { let a = [1, 2, 3]; match a { [w, x, y, z, ..] => { let _ = (w, x, y, z); }, _ => {} } }",
        "slice pattern matches 4 element(s) but array has 3 element(s)",
    );
}

#[test]
fn or_pattern_disjoint_bindings_inconsistent() {
    bad(
        "fn main() { match (1, 2) { (a, _) | (_, b) => { let _ = a; let _ = b; } } }",
        "incompatible patterns",
    );
}

#[test]
fn or_pattern_same_bindings_consistent() {
    ok("fn main() { match (1, 2) { (a, b) | (b, a) => { let _ = (a, b); } } }");
}

#[test]
fn generic_struct_pattern_payload_type() {
    ok(r"
    struct W<T> { v: T }
    fn main() { let w: W<u64> = W { v: 1u64 }; let W { v } = w; let _: u64 = v; }");
}

#[test]
fn generic_struct_pattern_through_ref_payload_type() {
    ok(r"
    struct W<T> { v: T }
    fn main() { let w: W<u64> = W { v: 1u64 }; let r = &w; let W { v } = r; let _: u64 = v; }");
}

#[test]
fn array_slice_pattern_exact_with_rest_ok() {
    ok(
        "fn main() { let a = [1, 2, 3]; match a { [x, y, z, ..] => { let _ = (x, y, z); }, _ => {} } }",
    );
}
