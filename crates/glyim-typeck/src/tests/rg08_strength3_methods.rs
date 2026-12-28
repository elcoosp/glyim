//! Builtin-method coverage tests: call every registered primitive/collection/
//! Option/Result/String method so the method-dispatch match arms are exercised.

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

#[test]
fn integer_abs_min_max_clamp() {
    ok("fn main() { let x: i32 = 10; let _ = x.abs(); let _ = x.min(1); let _ = x.max(1); }");
}

#[test]
fn integer_bit_count_methods() {
    ok(
        "fn main() { let x: u32 = 10; let _ = x.count_ones(); let _ = x.count_zeros(); let _ = x.leading_ones(); let _ = x.leading_zeros(); let _ = x.trailing_ones(); let _ = x.trailing_zeros(); }",
    );
}

#[test]
fn integer_arithmetic_methods() {
    ok(
        "fn main() { let x: i32 = 10; let _ = x.wrapping_add(1); let _ = x.wrapping_sub(1); let _ = x.wrapping_mul(2); let _ = x.saturating_add(1); let _ = x.saturating_sub(1); let _ = x.saturating_mul(2); let _ = x.checked_add(1); let _ = x.checked_sub(1); let _ = x.checked_mul(2); }",
    );
}

#[test]
fn integer_power_of_two_methods() {
    ok("fn main() { let x: u32 = 8; let _ = x.is_power_of_two(); let _ = x.next_power_of_two(); }");
}

#[test]
fn vec_capacity_and_mutation_methods() {
    ok(r"
    fn main() {
        let mut v: Vec<i32> = Vec::with_capacity(4);
        v.push(1);
        v.reserve(8);
        let _ = v.len();
        let _ = v.pop();
        v.truncate(0);
        v.clear();
        let _ = v;
    }");
}

#[test]
fn vec_slice_and_pointer_methods() {
    ok(r"
    fn main() {
        let v: Vec<i32> = Vec::new();
        let _ = v.as_slice();
        let _ = v.as_ptr();
        let _ = v.as_mut_ptr();
        let _ = v.iter();
        let _ = v.iter_mut();
        let _ = v.to_vec();
    }");
}

#[test]
fn vec_insert_remove_and_extend() {
    ok(r"
    fn main() {
        let mut v: Vec<i32> = Vec::new();
        let xs = [1, 2];
        v.extend_from_slice(&xs);
        v.insert(0, 3);
        let _ = v.remove(0);
    }");
}

#[test]
fn slice_copy_from_slice_and_split_at() {
    ok(
        "fn main() { let xs = [1, 2]; let mut ys = [0, 0]; ys.copy_from_slice(&xs); let _ = ys.split_at(1); }",
    );
}

#[test]
fn string_length_and_capacity_methods() {
    ok(r#"
    fn main() {
        let mut s = String::from("hi");
        let _ = s.len();
        let _ = s.is_empty();
        let _ = s.capacity();
        s.push_str("b");
        let _ = s.as_str();
        let _ = s.as_bytes();
        let _ = s.chars();
        let _ = s.find("a");
        s.clear();
        let _ = s;
    }"#);
}

#[test]
fn string_into_bytes_and_constructors() {
    ok(r#"
    fn main() {
        let s = String::from("hi");
        let _ = s.into_bytes();
        let _ = String::new();
        let _ = String::with_capacity(4);
    }"#);
}

#[test]
fn option_predicate_and_fallback_methods() {
    ok(r"
    fn main() {
        let o: Option<i32> = Option::Some(1);
        let _ = o.is_some();
        let _ = o.is_none();
        let _ = o.unwrap_or(0);
        let _ = o.unwrap_or_default();
        let _ = o.unwrap_or_else(|| 1);
        let _ = o.is_none_or(|x| x > 0);
        let _ = o.as_ref();
    }");
}

#[test]
fn option_take_and_unwrap() {
    ok(r"
    fn main() {
        let mut o: Option<i32> = Option::Some(1);
        let _ = o.take();
        let o2: Option<i32> = Option::Some(2);
        let _ = o2.unwrap();
    }");
}

#[test]
fn result_map_err_and_predicates() {
    ok(r"
    fn main() {
        let r: Result<i32, i32> = Result::Ok(1);
        let _ = r.is_ok();
        let _ = r.is_err();
        let _ = r.map_err(|e| e);
    }");
}

#[test]
fn box_into_inner_and_raw_roundtrip() {
    ok(r"
    fn main() {
        let b = Box::new(1);
        let b2 = Box::new(2);
        let p = Box::into_raw(b2);
        let b3 = Box::from_raw(p);
        let _ = Box::leak(b3);
    }");
}

#[test]
fn string_from_utf8_constructors() {
    ok(r"
    fn main() {
        let bytes: Vec<u8> = Vec::new();
        let _ = String::from_utf8(bytes);
        let _ = String::from_utf8_lossy(&[1u8, 2u8]);
    }");
}

// ---- user method resolution ----

#[test]
fn inherent_method_variants_compile() {
    ok(r"
    struct S { x: i32 }
    impl S {
        fn by_value(self) -> i32 { 1 }
        fn by_ref(&self) -> i32 { self.x }
        fn by_mut(&mut self) { self.x = 2; }
        fn assoc() -> i32 { 3 }
    }
    fn main() {
        let mut s = S { x: 1 };
        let _ = s.by_ref();
        s.by_mut();
        let _ = S::assoc();
        let _ = s.by_value();
    }");
}

#[test]
fn inherent_method_on_reference_receiver_ok() {
    ok(r"
    struct S { x: i32 }
    impl S { fn get(&self) -> i32 { self.x } }
    fn f(s: &S) -> i32 { s.get() }
    fn main() {}");
}

#[test]
fn inherent_method_return_type_checked() {
    bad(
        r"
        struct S;
        impl S { fn get(&self) -> i32 { 1 } }
        fn main() { let s = S; let _: bool = s.get(); }",
        "mismatched types: i32 vs bool",
    );
}

#[test]
fn inherent_method_arity_mismatch_errors() {
    bad(
        r"
        struct S;
        impl S { fn take(&self, x: i32) {} }
        fn main() { let s = S; s.take(); }",
        "argument",
    );
}

#[test]
fn generic_struct_method_instantiates_ok() {
    ok(r"
    struct W<T> { v: T }
    impl<T> W<T> { fn get(&self) -> T { self.v } }
    fn main() {
        let w = W { v: 1 };
        let _: i32 = w.get();
        let b = W { v: true };
        let _: bool = b.get();
    }");
}

#[test]
fn method_defined_in_later_module_ok() {
    ok(r"
    mod m {
        pub struct S { pub x: i32 }
        impl S { fn get(&self) -> i32 { self.x } }
    }
    fn main() { let s = m::S { x: 1 }; let _: i32 = s.get(); }");
}

#[test]
fn method_on_field_after_self_access_ok() {
    ok(r"
    struct Inner { x: i32 }
    impl Inner { fn get(&self) -> i32 { self.x } }
    struct Outer { inner: Inner }
    impl Outer { fn get_inner(&self) -> i32 { self.inner.get() } }
    fn main() { let o = Outer { inner: Inner { x: 1 } }; let _: i32 = o.get_inner(); }");
}

#[test]
fn trait_method_on_generic_param_ok() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct D;
    impl Speak for D { fn speak(&self) -> i32 { 1 } }
    fn call<T: Speak>(x: T) -> i32 { x.speak() }
    fn main() { let _ = call(D); }");
}

#[test]
fn trait_method_on_reference_param_ok() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct D;
    impl Speak for D { fn speak(&self) -> i32 { 1 } }
    fn call<T: Speak>(x: &T) -> i32 { x.speak() }
    fn main() { let d = D; let _ = call(&d); }");
}

#[test]
fn trait_method_explicit_receiver_ref_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S;
    impl T for S { fn f(&self) -> i32 { 1 } }
    fn main() { let s = S; let _: i32 = s.f(); let _ = (&s).f(); }");
}

#[test]
fn result_map_closure_method_ok() {
    ok(r"
    fn main() {
        let r: Result<i32, bool> = Result::Ok(1);
        let _ = r.map(|x| x + 1);
    }");
}

#[test]
fn option_map_closure_method_ok() {
    ok(r"
    fn main() {
        let o: Option<i32> = Option::Some(1);
        let _ = o.map(|x| x + 1);
    }");
}

#[test]
fn generic_generic_method_missing_method_errors() {
    bad(
        r"
        trait T { fn a(&self); }
        fn call<X: T>(x: X) { x.nope(); }",
        "no method `nope` found for type",
    );
}

#[test]
fn method_arity_mismatch_via_trait_errors() {
    bad(
        r"
        trait T { fn take(&self, x: i32); }
        struct S;
        impl T for S { fn take(&self, x: i32) {} }
        fn main() { let s = S; s.take(); }",
        "argument",
    );
}

// ---- builtin method receiver shapes ----

#[test]
fn to_string_on_string_reference_ok() {
    ok("fn f(s: &String) { let _ = s.to_string(); } fn main() {}");
}

#[test]
fn to_string_on_u8_slice_reference_ok() {
    ok("fn f(s: &[u8]) { let _ = s.to_string(); } fn main() {}");
}

#[test]
fn clone_on_string_and_vec_ok() {
    ok(r"
    fn f(s: String, v: &Vec<i32>) { let _ = s.clone(); let _ = v.clone(); }
    fn main() {}");
}

#[test]
fn array_pointer_and_len_methods_ok() {
    ok("fn main() { let a = [1, 2, 3]; let _ = a.as_ptr(); let _ = a.len(); }");
}

#[test]
fn tuple_clone_method_ok() {
    ok("fn main() { let t = (1, true); let _ = t.clone(); }");
}

#[test]
fn reference_to_string_clone_method_ok() {
    ok("fn f(s: &String) { let _ = s.clone(); } fn main() {}");
}

#[test]
fn concrete_bool_to_string_no_method_errors() {
    bad(
        "fn main() { let b = true; let _ = b.to_string(); }",
        "no method",
    );
}

#[test]
fn vec_to_string_no_method_errors() {
    bad(
        "fn main() { let v: Vec<i32> = Vec::new(); let _ = v.to_string(); }",
        "no method",
    );
}

#[test]
fn slice_len_and_as_ptr_ok() {
    ok("fn f(s: &[i32]) { let _ = s.len(); let _ = s.as_ptr(); } fn main() {}");
}

#[test]
fn array_reference_len_ok() {
    ok("fn f(a: &[i32; 2]) -> usize { a.len() } fn main() {}");
}

#[test]
fn dyn_trait_object_method_call_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S;
    impl T for S { fn f(&self) -> i32 { 1 } }
    fn main() { let s = S; let d: &dyn T = &s; let _: i32 = d.f(); }");
}

#[test]
fn boxed_dyn_trait_object_method_call_ok() {
    ok(r"
    trait T { fn f(&self) -> i32; }
    struct S;
    impl T for S { fn f(&self) -> i32 { 1 } }
    fn main() { let b: Box<dyn T> = Box::new(S); let _: i32 = b.f(); }");
}

#[test]
fn method_call_on_string_literal_ok() {
    ok("fn main() { let _ = \"abc\".len(); }");
}

#[test]
fn method_call_on_owned_value_with_ref_receiver_ok() {
    ok(r"
    struct S { x: i32 }
    impl S { fn get(&self) -> i32 { self.x } }
    fn main() { let s = S { x: 1 }; let _ = s.get(); }");
}

#[test]
fn method_call_on_mut_binding_ok() {
    ok(r"
    trait T { fn m(&mut self); }
    struct S;
    impl T for S { fn m(&mut self) {} }
    fn main() { let mut s = S; s.m(); }");
}

#[test]
fn method_on_generic_associated_call_ok() {
    ok(r"
    trait T { type Out; fn get(&self) -> Self::Out; }
    struct S;
    impl T for S { type Out = i32; fn get(&self) -> i32 { 1 } }
    fn main() { let s = S; let _: i32 = s.get(); }");
}

#[test]
fn inherent_method_generic_param_is_checked() {
    ok(r"
    struct S;
    impl S { fn id<U>(x: U) -> U { x } }
    fn main() { let _: i32 = S::id(1); }");
}

// ---- deref / tuple field access ----

#[test]
fn deref_field_access_ok() {
    ok(r"
    struct Inner { x: i32 }
    struct Wrap { inner: Inner }
    impl Deref for Wrap {
        type Target = Inner;
        fn deref(&self) -> &Inner { &self.inner }
    }
    fn main() { let w = Wrap { inner: Inner { x: 1 } }; let _: i32 = w.x; }");
}

#[test]
fn deref_method_call_ok() {
    ok(r"
    struct Inner { x: i32 }
    impl Inner { fn get(&self) -> i32 { self.x } }
    struct Wrap { inner: Inner }
    impl Deref for Wrap {
        type Target = Inner;
        fn deref(&self) -> &Inner { &self.inner }
    }
    fn main() { let w = Wrap { inner: Inner { x: 1 } }; let _: i32 = w.get(); }");
}

#[test]
fn tuple_field_access_ok() {
    ok("fn main() { let t = (1, true); let _: i32 = t.0; let _: bool = t.1; }");
}

#[test]
fn tuple_field_access_type_checked() {
    bad(
        "fn main() { let t = (1, true); let _: bool = t.0; }",
        "mismatched types",
    );
}

#[test]
fn reference_field_auto_deref_ok() {
    ok("struct S { x: i32 } fn f(s: &S) -> i32 { s.x } fn main() {}");
}

#[test]
fn mutable_reference_field_auto_deref_ok() {
    ok("struct S { x: i32 } fn f(s: &mut S) -> i32 { s.x } fn main() {}");
}

#[test]
fn nested_field_access_ok() {
    ok(r"
    struct A { x: i32 }
    struct B { a: A }
    fn main() { let b = B { a: A { x: 1 } }; let _: i32 = b.a.x; }");
}
