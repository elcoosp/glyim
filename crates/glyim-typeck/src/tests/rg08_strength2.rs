//! Second round of focused tests targeting surviving mutants in RG-08.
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

fn messages(src: &str) -> Vec<String> {
    compile(src)
        .diagnostics
        .iter()
        .map(|d| d.message.clone())
        .collect()
}

// ---- comparison operand kinds ----

#[test]
fn string_adt_eq_ok() {
    ok("fn main() { let a = String::from(\"a\"); let b = String::from(\"b\"); let _ = a == b; }");
}

#[test]
fn string_adt_ne_ok() {
    ok("fn main() { let a = String::from(\"a\"); let b = String::from(\"b\"); let _ = a != b; }");
}

#[test]
fn str_literal_eq_ok() {
    ok("fn main() { let _ = \"a\" == \"b\"; let _ = \"a\" != \"b\"; }");
}

#[test]
fn ref_adt_string_eq_ok() {
    ok("fn f(a: &String, b: &String) -> bool { a == b } fn main() {}");
}

#[test]
fn ref_str_eq_ok() {
    ok("fn f(a: &str, b: &str) -> bool { a == b } fn main() {}");
}

#[test]
fn slice_u8_ref_eq_ok() {
    ok("fn f(a: &[u8], b: &[u8]) -> bool { a == b } fn main() {}");
}

#[test]
fn slice_i32_ref_eq_errors() {
    bad(
        "fn f(a: &[i32], b: &[i32]) -> bool { a == b } fn main() {}",
        "comparison operator not defined",
    );
}

#[test]
fn ref_i32_eq_errors() {
    bad(
        "fn f(a: &i32, b: &i32) -> bool { a == b } fn main() {}",
        "comparison operator not defined",
    );
}

#[test]
fn raw_ptr_eq_ok() {
    ok("fn main() { let x = 1; let a: *const i32 = &x; let b: *const i32 = &x; let _ = a == b; }");
}

#[test]
fn tuple_eq_ok() {
    ok("fn main() { let a = (1, true); let b = (2, false); let _ = a == b; }");
}

#[test]
fn array_eq_ok() {
    ok("fn main() { let a = [1, 2]; let b = [3, 4]; let _ = a == b; }");
}

#[test]
fn enum_eq_ok() {
    ok("enum E { A, B } fn main() { let a = E::A; let b = E::B; let _ = a == b; }");
}

#[test]
fn char_float_eq_ok() {
    ok("fn main() { let _ = 'a' == 'b'; let _ = 1.0f64 < 2.0f64; }");
}

// ---- indexing operand kinds ----

#[test]
fn vec_index_ok() {
    ok("fn main() { let v: Vec<i32> = Vec::new(); let _ = v[0]; }");
}

#[test]
fn ref_vec_index_ok() {
    ok("fn f(v: &Vec<i32>) { let _ = v[0]; } fn main() {}");
}

#[test]
fn slice_ref_index_ok() {
    ok("fn f(s: &[i32]) -> i32 { s[0] } fn main() {}");
}

#[test]
fn index_non_indexable_errors() {
    bad(
        "fn main() { let x = 1; let _ = x[0]; }",
        "indexing operation requires array, slice, Vec, or str type",
    );
}

#[test]
fn index_struct_errors() {
    bad(
        "struct S { x: i32 } fn main() { let s = S { x: 1 }; let _ = s[0]; }",
        "indexing operation requires array, slice, Vec, or str type",
    );
}

#[test]
fn nested_array_index_ok() {
    ok("fn main() { let m = [[1, 2], [3, 4]]; let _ = m[0][0]; }");
}

// ---- builtin methods ----

#[test]
fn clone_on_primitive_kinds_ok() {
    ok(
        "fn main() { let _ = true.clone(); let _ = 'a'.clone(); let _ = 1.0f64.clone(); let _ = 1u8.clone(); }",
    );
}

#[test]
fn clone_on_reference_ok() {
    ok("fn main() { let x = 1; let r = &x; let y: i32 = r.clone(); let _ = y; }");
}

#[test]
fn into_on_i32_copy_ok() {
    ok("fn main() { let x: i32 = 1; let y: i32 = x.into(); let _ = y; }");
}

#[test]
fn into_on_ref_ok() {
    ok("fn main() { let x: i32 = 1; let r: &i32 = &x; let s: &i32 = r.into(); let _ = s; }");
}

#[test]
fn to_string_on_integers_uses_helpers() {
    ok(r"
    fn i32_to_string(v: i32) -> String { let _ = v; String::new() }
    fn u16_to_string(v: u16) -> String { let _ = v; String::new() }
    fn i64_to_string(v: i64) -> String { let _ = v; String::new() }
    fn u32_to_string(v: u32) -> String { let _ = v; String::new() }
    fn u64_to_string(v: u64) -> String { let _ = v; String::new() }
    fn i128_to_string(v: i128) -> String { let _ = v; String::new() }
    fn u128_to_string(v: u128) -> String { let _ = v; String::new() }
    fn main() {
        let a: i32 = 1; let _ = a.to_string();
        let b: u16 = 1; let _ = b.to_string();
        let c: i64 = 1; let _ = c.to_string();
        let d: u32 = 1; let _ = d.to_string();
        let e: u64 = 1; let _ = e.to_string();
        let f: i128 = 1; let _ = f.to_string();
        let g: u128 = 1; let _ = g.to_string();
    }");
}

#[test]
fn to_string_on_str_slice_ok() {
    ok("fn f(s: &str) { let _ = s.to_string(); } fn main() {}");
}

#[test]
fn len_on_collections_ok() {
    ok(
        "fn f(s: &str, v: &Vec<i32>, a: &[i32]) { let _ = s.len(); let _ = v.len(); let _ = a.len(); let _ = [1, 2, 3].len(); } fn main() {}",
    );
}

#[test]
fn push_pop_vec_ok() {
    ok(
        "fn main() { let mut v: Vec<i32> = Vec::new(); v.push(1); let _ = v.pop(); let _ = v.is_empty(); }",
    );
}

#[test]
fn push_str_string_ok() {
    ok("fn main() { let mut s = String::from(\"a\"); s.push_str(\"b\"); let _ = s.is_empty(); }");
}

#[test]
fn as_ptr_as_mut_ptr_ok() {
    ok(r#"
    fn main() {
        let mut s = String::from("a");
        let p: *const u8 = s.as_ptr();
        let q: *mut u8 = s.as_mut_ptr();
        let _ = (p, q);
    }"#);
}

#[test]
fn ptr_arith_add_sub_ok() {
    ok(
        "fn main() { let x = 1; let p: *const i32 = &x; let q = p.add(1); let r = p.sub(1); let _ = (q, r); }",
    );
}

#[test]
fn user_clone_impl_ok() {
    ok(r"
    trait Clone2 { fn clone(&self) -> Self; }
    struct S { x: i32 }
    impl Clone2 for S { fn clone(&self) -> S { S { x: self.x } } }
    fn main() { let s = S { x: 1 }; let t = s.clone(); let _ = t; }");
}

// ---- patterns ----

#[test]
fn ref_binding_pattern_ok() {
    ok("fn main() { let x = 1; match x { ref y => { let z: i32 = *y; let _ = z; } } }");
}

#[test]
fn ref_mut_binding_pattern_ok() {
    ok("fn main() { let mut x = 1; match x { ref mut y => { *y = 2; } } }");
}

#[test]
fn let_ref_binding_ok() {
    ok("fn main() { let ref x = 1; let y: i32 = *x; let _ = y; }");
}

#[test]
fn slice_pattern_rest_middle_ok() {
    ok(
        "fn main() { let a = [1, 2, 3, 4]; match a { [x, .., y] => { let _ = (x, y); }, _ => {} } }",
    );
}

#[test]
fn ref_slice_pattern_ok() {
    ok("fn f(s: &[i32]) { match s { [a, b] => { let _ = (a, b); }, _ => {} } } fn main() {}");
}

#[test]
fn or_pattern_binding_ok() {
    ok("fn main() { match 1 { n @ (1 | 2) => { let _ = n; }, _ => {} } }");
}

#[test]
fn enum_pattern_against_wrong_type_errors() {
    bad(
        "enum E { A } fn main() { match 5 { E::A => {}, _ => {} } }",
        "pattern is a variant of",
    );
}

// ---- unsafe fn lint ----

#[test]
fn unsafe_fn_call_warns_outside_block() {
    let out = compile("unsafe fn f() {} fn main() { f(); }");
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.message.contains("outside of an `unsafe` block")),
        "expected unsafe call warning, got {:?}",
        messages("unsafe fn f() {} fn main() { f(); }")
    );
}

#[test]
fn unsafe_fn_call_in_unsafe_block_is_clean() {
    ok("unsafe fn f() {} fn main() { unsafe { f(); } }");
}

#[test]
fn allow_attribute_silences_unsafe_fn_call() {
    ok("unsafe fn f() {} #[allow(unsafe_fn_call)] fn main() { f(); }");
}

#[test]
fn allow_warnings_attribute_silences_unsafe_fn_call() {
    ok("unsafe fn f() {} #[allow(warnings)] fn main() { f(); }");
}

#[test]
fn deny_attribute_escalates_unsafe_fn_call() {
    let src = "unsafe fn f() {} #[deny(unsafe_fn_call)] fn main() { f(); }";
    let out = compile(src);
    assert_eq!(out.diagnostics.len(), 1, "got {:?}", messages(src));
    assert!(matches!(
        out.diagnostics[0].severity,
        glyim_diag::DiagSeverity::Error
    ));
}

#[test]
fn warn_attribute_keeps_unsafe_fn_call_warning() {
    let src = "unsafe fn f() {} #[warn(unsafe_fn_call)] fn main() { f(); }";
    let out = compile(src);
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.message.contains("outside of an `unsafe` block")),
        "got {:?}",
        messages(src)
    );
}

// ---- dyn unsizing ----

#[test]
fn box_dyn_unsizing_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S { x: i32 }
    impl T for S { fn f(&self) -> i32 { self.x } }
    fn use_t(t: Box<dyn T>) -> i32 { t.f() }
    fn main() { let s = S { x: 1 }; let b: Box<dyn T> = Box::new(s); let _ = use_t(b); }");
}

#[test]
fn ref_dyn_unsizing_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S { x: i32 }
    impl T for S { fn f(&self) -> i32 { self.x } }
    fn use_t(t: &dyn T) -> i32 { t.f() }
    fn main() { let s = S { x: 1 }; let _ = use_t(&s); }");
}

#[test]
fn box_dyn_missing_impl_errors() {
    bad(
        r"
    trait T { fn f(&self) -> i32; }
    struct S { x: i32 }
    struct U;
    impl T for S { fn f(&self) -> i32 { self.x } }
    fn main() { let u = U; let b: Box<dyn T> = Box::new(u); let _ = b; }",
        "trait `T` is not implemented for",
    );
}

// ---- try operator ----

#[test]
fn try_operator_same_error_type_ok() {
    ok(
        "fn f(r: Result<i32, bool>) -> Result<i32, bool> { let v = r?; Result::Ok(v) } fn main() {}",
    );
}

#[test]
fn try_operator_option_ok() {
    ok("fn f(o: Option<i32>) -> Option<i32> { let v = o?; Option::Some(v) } fn main() {}");
}

#[test]
fn try_operator_mismatched_error_type_errors() {
    bad(
        "fn f(r: Result<i32, i32>) -> Result<i32, bool> { let v = r?; Result::Ok(v) } fn main() {}",
        "mismatched types",
    );
}

// ---- generic and argument inference ----

#[test]
fn generic_two_param_call_ok() {
    ok(
        "fn pair<A, B>(a: A, b: B) -> (A, B) { (a, b) } fn main() { let p = pair(1, true); let _ = p; }",
    );
}

#[test]
fn call_too_few_args_errors() {
    bad(
        "fn f(a: i32, b: i32) -> i32 { a + b } fn main() { let _ = f(1); }",
        "argument(s) but 1 were supplied",
    );
}

#[test]
fn call_tuple_arg_mismatch_errors() {
    bad(
        "fn f(x: (i32, i32)) {} fn main() { f((1, true)); }",
        "mismatched types",
    );
}

#[test]
fn call_struct_arg_mismatch_errors() {
    bad(
        "struct A { x: i32 } struct B { x: i32 } fn f(a: A) {} fn main() { f(B { x: 1 }); }",
        "mismatched types",
    );
}

// ---- struct literals ----

#[test]
fn struct_literal_missing_field_errors() {
    bad(
        "struct P { x: i32, y: i32 } fn main() { let _ = P { x: 1 }; }",
        "missing field",
    );
}

#[test]
fn struct_literal_unknown_field_errors() {
    bad(
        "struct P { x: i32 } fn main() { let _ = P { x: 1, z: 2 }; }",
        "no field",
    );
}

#[test]
fn struct_literal_wrong_field_type_errors() {
    bad(
        "struct P { x: i32 } fn main() { let _ = P { x: true }; }",
        "mismatched types",
    );
}

#[test]
fn struct_literal_spread_wrong_type_errors() {
    bad(
        "struct P { x: i32 } fn main() { let _ = P { x: 1, ..5 }; }",
        "mismatched types",
    );
}

#[test]
fn nested_struct_field_access_ok() {
    ok(
        "struct P { x: i32 } struct Q { p: P } fn main() { let q = Q { p: P { x: 1 } }; let _ = q.p.x; }",
    );
}

#[test]
fn field_access_on_reference_ok() {
    ok("struct P { x: i32 } fn f(p: &P) -> i32 { p.x } fn main() {}");
}

#[test]
fn field_access_wrong_name_errors() {
    bad(
        "struct P { x: i32 } fn main() { let p = P { x: 1 }; let _ = p.y; }",
        "no field `y`",
    );
}

#[test]
fn tuple_field_index_wrong_errors() {
    bad("fn main() { let t = (1, true); let _ = t.5; }", "no field");
}

// ---- closures ----

#[test]
fn closure_block_body_ok() {
    ok("fn main() { let f = |x: i32| { let y = x + 1; y }; let _ = f(1); }");
}

#[test]
fn closure_two_params_ok() {
    ok("fn main() { let f = |a: i32, b: bool| a; let _ = f(1, true); }");
}

#[test]
fn closure_captured_var_by_ref_ok() {
    ok("fn main() { let x = 1; let f = || x + 1; let _ = f(); }");
}

#[test]
fn closure_as_fn_pointer_arg_ok() {
    ok(
        "fn apply(f: fn(i32) -> i32, x: i32) -> i32 { f(x) } fn main() { let _ = apply(|x| x + 1, 1); }",
    );
}

// ---- method dispatch corners ----

#[test]
fn ambiguous_method_call_errors() {
    bad(
        r"
    trait A { fn f(&self) -> i32; }
    trait B { fn f(&self) -> i32; }
    struct S;
    impl A for S { fn f(&self) -> i32 { 1 } }
    impl B for S { fn f(&self) -> i32 { 2 } }
    fn main() { let s = S; let _ = s.f(); }",
        "multiple",
    );
}

#[test]
fn method_returning_self_ok() {
    ok(r"
    struct S { x: i32 }
    impl S { fn id(&self) -> Self { S { x: self.x } } }
    fn main() { let s = S { x: 1 }; let t = s.id(); let _ = t; }");
}

#[test]
fn generic_method_on_generic_impl_ok() {
    ok(r"
    struct W<T> { v: T }
    impl<T> W<T> { fn map<U>(self, f: fn(T) -> U) -> W<U> { W { v: f(self.v) } } }
    fn main() { let w = W { v: 1 }; let _ = w.map(|x| x > 0); }");
}

#[test]
fn trait_method_on_dyn_receiver_ok() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct Dog;
    impl Speak for Dog { fn speak(&self) -> i32 { 1 } }
    fn call(d: &dyn Speak) -> i32 { d.speak() }
    fn main() {}");
}

#[test]
fn inherent_method_on_reference_to_generic_vec_ok() {
    ok("fn f(v: &Vec<i32>) -> usize { v.len() } fn main() {}");
}

// ---- match guards containing each expression kind ----
// Each guard references a pattern binding, so if the guard subtree is also
// checked standalone by the driving loop (instead of only inside the arm's
// pattern scope), an extra unresolved-name diagnostic appears.

#[test]
fn guard_contains_if_expression_ok() {
    ok("fn main() { match 1 { x if if x > 0 { true } else { false } => {}, _ => {} } }");
}

#[test]
fn guard_contains_block_ok() {
    ok("fn main() { match 1 { x if { let y = x; y > 0 } => {}, _ => {} } }");
}

#[test]
fn guard_contains_loop_with_break_ok() {
    ok("fn main() { match 1 { x if loop { break x > 0; } => {}, _ => {} } }");
}

#[test]
fn guard_contains_while_in_block_ok() {
    ok("fn main() { match 1 { x if { while x > 0 { break; } true } => {}, _ => {} } }");
}

#[test]
fn guard_contains_for_in_block_ok() {
    ok("fn main() { match 1 { x if { for i in [x] { let _ = i; } true } => {}, _ => {} } }");
}

#[test]
fn guard_contains_nested_match_ok() {
    ok("fn main() { match 1 { x if match x { 0 => false, _ => true } => {}, _ => {} } }");
}

#[test]
fn guard_contains_call_ok() {
    ok("fn f(v: i32) -> bool { v > 0 } fn main() { match 1 { x if f(x) => {}, _ => {} } }");
}

#[test]
fn guard_contains_index_ok() {
    ok("fn main() { match ([1, 2],) { (a,) if a[0] > 0 => {}, _ => {} } }");
}

// ---- or-pattern binding consistency ----

#[test]
fn or_pattern_consistent_bindings_ok() {
    ok("fn main() { match (1, 2) { (a, _) | (_, a) => { let _ = a; } } }");
}

#[test]
fn or_pattern_inconsistent_bindings_in_tuple_errors() {
    bad(
        "fn main() { match (1, 2) { (a, b) | (a, _) => { let _ = (a, b); } } }",
        "incompatible patterns",
    );
}

#[test]
fn or_pattern_inconsistent_bindings_in_slice_errors() {
    bad(
        "fn main() { let a = [1, 2]; match a { [x, y] | [x, ..] => { let _ = (x, y); }, _ => {} } }",
        "incompatible patterns",
    );
}

#[test]
fn or_pattern_inconsistent_bindings_in_struct_errors() {
    bad(
        "struct S { x: i32, y: i32 } fn main() { let s = S { x: 1, y: 2 }; match s { S { x: a, y: b } | S { x: a, y: _ } => { let _ = (a, b); } } }",
        "incompatible patterns",
    );
}

// ---- pattern bindings on references and slices ----

#[test]
fn slice_pattern_rest_alone_ok() {
    ok("fn main() { let a = [1, 2, 3]; match a { [..] => {}, } }");
}

#[test]
fn slice_pattern_on_ref_slice_ok() {
    ok("fn f(s: &[i32]) { match s { [a, ..] => { let _ = a; }, _ => {} } } fn main() {}");
}

// ---- item and signature forms ----

#[test]
fn extern_c_fn_call_ok() {
    ok("extern \"C\" fn f() {} fn main() { f(); }");
}

#[test]
fn extern_system_fn_call_ok() {
    ok("extern \"system\" fn f() {} fn main() { f(); }");
}

#[test]
fn type_alias_resolves_ok() {
    ok("type Alias = i32; fn main() { let x: Alias = 1; let _ = x; }");
}

#[test]
fn explicit_lifetime_fn_sig_ok() {
    ok("fn f<'a>(x: &'a i32) -> &'a i32 { x } fn main() {}");
}

#[test]
fn inherent_associated_fn_returning_self_ok() {
    ok("struct S; impl S { fn make() -> Self { S } } fn main() { let _ = S::make(); }");
}

#[test]
fn trait_default_method_returning_self_ok() {
    ok(
        "trait T { fn id(self) -> Self { self } } struct S; impl T for S {} fn main() { let s = S; let _ = s.id(); }",
    );
}

#[test]
fn module_struct_literal_ok() {
    ok("mod m { pub struct S { pub x: i32 } } fn main() { let _ = m::S { x: 1 }; }");
}

#[test]
fn generic_bound_trait_method_call_ok() {
    ok(
        "trait T { fn f(&self) -> i32; } struct S; impl T for S { fn f(&self) -> i32 { 1 } } fn f2<T: T>(x: &T) -> i32 { x.f() } fn main() {}",
    );
}

#[test]
fn enum_in_module_match_ok() {
    ok(
        "mod m { pub enum E { A, B } } fn main() { let e = m::E::A; match e { m::E::A => {}, m::E::B => {} } }",
    );
}

// ---- GSX components and dynamic views ----

fn diag_lacks(src: &str, needle: &str) {
    let msgs = messages(src);
    assert!(
        !msgs.iter().any(|m| m.contains(needle)),
        "unexpected diagnostic containing {needle:?}: {msgs:?}"
    );
}

#[test]
fn gsx_component_struct_props_ok() {
    ok(
        "struct P { title: i32 } fn Card(p: P) -> String { \"x\" } fn main() { let _v = <Card title={1} />; }",
    );
}

#[test]
fn gsx_component_single_value_input_ok() {
    ok("fn One(x: i32) -> String { \"x\" } fn main() { let _v = <One value={1} />; }");
}

#[test]
fn gsx_component_unknown_prop_errors() {
    bad(
        "struct P { title: i32 } fn Card(p: P) -> String { \"x\" } fn main() { let _v = <Card nope={1} />; }",
        "unknown prop `nope` for component `Card`",
    );
}

#[test]
fn gsx_component_missing_prop_errors() {
    bad(
        "struct P { title: i32 } fn Card(p: P) -> String { \"x\" } fn main() { let _v = <Card />; }",
        "missing prop(s) `title` for component `Card`",
    );
}

#[test]
fn gsx_component_duplicate_prop_errors() {
    bad(
        "struct P { title: i32 } fn Card(p: P) -> String { \"x\" } fn main() { let _v = <Card title={1} title={2} />; }",
        "duplicate prop `title` for component `Card`",
    );
}

#[test]
fn gsx_component_no_props_with_attr_errors() {
    bad(
        "fn Empty() -> String { \"x\" } fn main() { let _v = <Empty foo={1} />; }",
        "component `Empty` takes no props",
    );
}

#[test]
fn gsx_component_single_input_two_attrs_errors() {
    bad(
        "fn One(x: i32) -> String { \"x\" } fn main() { let _v = <One a={1} b={2} />; }",
        "takes exactly one attribute",
    );
}

#[test]
fn gsx_component_single_input_no_attr_errors() {
    bad(
        "fn One(x: i32) -> String { \"x\" } fn main() { let _v = <One />; }",
        "takes exactly one attribute",
    );
}

#[test]
fn gsx_dynamic_attr_is_known_prop() {
    let src = "fn main() { let x = true; let _v = <p class={x}>\"hi\"</p>; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_dynamic_hole_ok() {
    let src = "fn main() { let x = 1; let _v = <p>\"{x}\"</p>; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_valid_click_event_ok() {
    let src = "fn main() { let _v = <button on:click={1}>\"x\"</button>; }";
    diag_lacks(src, "unknown event");
}

#[test]
fn gsx_unknown_event_errors() {
    bad(
        "fn main() { let _v = <p on:nope={1}>\"x\"</p>; }",
        "unknown event `on:nope` for this element",
    );
}

#[test]
fn gsx_valid_bind_prop_ok() {
    let src = "fn main() { let _v = <input bind:value={1} />; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_invalid_bind_prop_errors() {
    bad(
        "fn main() { let _v = <p bind:value={1}>\"x\"</p>; }",
        "unknown prop `value` for `bind:`",
    );
}

#[test]
fn gsx_unknown_plain_prop_errors() {
    bad(
        "fn main() { let _v = <p foo=\"bar\">\"x\"</p>; }",
        "unknown prop `foo` on this element",
    );
}

#[test]
fn gsx_spread_struct_class_ok() {
    let src = "struct S { class: i32 } fn main() { let s = S { class: 1 }; let _v = <p {..s}>\"x\"</p>; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_spread_unknown_field_errors() {
    bad(
        "struct S { nope: i32 } fn main() { let s = S { nope: 1 }; let _v = <p {..s}>\"x\"</p>; }",
        "unknown prop `nope` on this element",
    );
}

#[test]
fn gsx_spread_non_struct_errors() {
    bad(
        "fn main() { let s = 5; let _v = <p {..s}>\"x\"</p>; }",
        "spread requires a struct value",
    );
}

#[test]
fn gsx_spread_non_place_errors() {
    bad(
        "struct S { class: i32 } fn main() { let _v = <p {..S { class: 1 }}>\"x\"</p>; }",
        "spread requires a place expression in this slice",
    );
}

#[test]
fn gsx_for_region_array_ok() {
    let src = "fn main() { let xs = [1, 2]; let _v = <p>{for x in xs { let _ = x; }}</p>; }";
    diag_lacks(src, "is not iterable");
}

#[test]
fn gsx_for_region_integer_errors() {
    bad(
        "fn main() { let _v = <p>{for x in 5 { let _ = x; }}</p>; }",
        "is not iterable",
    );
}

#[test]
fn gsx_if_hole_ok() {
    let src = "fn main() { let _v = <p>{if true { \"a\" } else { \"b\" }}</p>; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_match_hole_ok() {
    let src = "fn main() { let _v = <p>{match 1 { _ => \"a\" }}</p>; }";
    diag_lacks(src, "unknown prop");
}

#[test]
fn gsx_block_hole_ok() {
    let src = "fn main() { let _v = <p>{ { \"a\" } }</p>; }";
    diag_lacks(src, "unknown prop");
}

// ---- for-loop over owned builtins ----

#[test]
fn for_over_owned_vec_reports_hint() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); for x in v { let _ = x; } }",
        "is not iterable",
    );
}

#[test]
fn for_over_array_value_ok() {
    ok("fn main() { let v = [1, 2, 3]; for x in v { let _ = x; } }");
}

#[test]
fn guard_contains_method_call_ok() {
    ok(
        "struct S { v: i32 } impl S { fn get(&self) -> i32 { self.v } } fn make() -> (S, i32) { (S { v: 1 }, 0) } fn main() { match make() { (s, _) if s.get() > 0 => {}, _ => {} } }",
    );
}

#[test]
fn guard_contains_field_ok() {
    ok(
        "struct S { v: i32 } fn make() -> (S, i32) { (S { v: 1 }, 0) } fn main() { match make() { (s, _) if s.v > 0 => {}, _ => {} } }",
    );
}

#[test]
fn guard_contains_unary_ok() {
    ok("fn main() { match 1 { x if -x < 0 => {}, _ => {} } }");
}

#[test]
fn guard_contains_cast_ok() {
    ok("fn main() { match 1 { x if (x as i64) > 0 => {}, _ => {} } }");
}

#[test]
fn guard_contains_ref_ok() {
    ok("fn main() { match 1 { x if &x == &x => {}, _ => {} } }");
}

#[test]
fn guard_contains_array_index_ok() {
    ok("fn main() { match 1 { x if [x][0] > 0 => {}, _ => {} } }");
}

#[test]
fn guard_contains_struct_literal_ok() {
    ok("struct S { v: i32 } fn main() { match 1 { x if S { v: x }.v > 0 => {}, _ => {} } }");
}

#[test]
fn guard_contains_closure_ok() {
    ok("fn main() { match 1 { x if (|| x > 0)() => {}, _ => {} } }");
}

#[test]
fn guard_contains_try_ok() {
    ok(
        "fn f(r: Result<i32, bool>) -> Result<i32, bool> { match r { x if x? > 0 => { Result::Ok(1) }, _ => { Result::Ok(0) } } } fn main() {}",
    );
}

#[test]
fn guard_contains_tuple_ok() {
    ok("fn main() { match 1 { x if (x, true).1 => {}, _ => {} } }");
}

#[test]
fn guard_contains_range_ok() {
    ok("fn main() { match 1 { x if { let r = 0..x; true } => {}, _ => {} } }");
}

#[test]
fn guard_contains_assign_ok() {
    ok("fn main() { match 1 { x if { let mut y = x; y = x; y > 0 } => {}, _ => {} } }");
}

#[test]
fn guard_contains_return_ok() {
    ok("fn f() -> bool { match 1 { x if return x > 0 => {}, _ => {} } false } fn main() {}");
}

#[test]
fn match_ref_enum_pattern_ok() {
    ok(
        "fn main() { let o = Option::Some(1); match &o { Option::Some(_) => {}, Option::None => {} } }",
    );
}

#[test]
fn or_pattern_ref_binding_missing_in_alt_errors() {
    bad(
        "fn main() { let x = 1; match x { ref a | 1 => { let _ = a; } } }",
        "incompatible patterns",
    );
}
