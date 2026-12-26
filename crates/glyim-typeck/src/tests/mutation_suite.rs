//! Broad expression/statement coverage added for mutation strength (RG-08).
//! Each case compiles one small program through the real pipeline and
//! asserts the diagnostic outcome.

use glyim_span::FileId;
use glyim_test::assert_has_errors;
use glyim_test::assert_no_errors;
use glyim_test::harness::compiler::{CompileOutput, PipelineCompiler, TestCompiler};
use glyim_test::mock::MockCodegen;
use std::sync::Arc;

fn compile_flags(src: &str, flags: &[String]) -> CompileOutput {
    let backend = Arc::new(MockCodegen::new());
    PipelineCompiler::new(backend).compile(
        src,
        std::path::Path::new("test.g"),
        FileId::from_usize(1),
        flags,
    )
}

fn compile(src: &str) -> CompileOutput {
    compile_flags(src, &[])
}

fn ok(src: &str) {
    let out = compile(src);
    assert_no_errors(&out.diagnostics);
}

fn bad(src: &str) {
    let out = compile(src);
    assert_has_errors(&out.diagnostics);
}

// ---- binary and unary operators ----

#[test]
fn arithmetic_operators() {
    ok(
        "fn main() { let a = 1 + 2 - 3 * 4 / 2 % 3; let b = -a; let c = !true; let _ = (a, b, c); }",
    );
}

#[test]
fn bitwise_and_shift_operators() {
    ok("fn main() { let a = 3 & 1 | 2 ^ 4; let b = a << 1; let c = a >> 1; let _ = (a, b, c); }");
}

#[test]
fn comparison_operators() {
    ok(
        "fn main() { let _ = 1 == 1; let _ = 1 != 2; let _ = 1 < 2; let _ = 1 <= 2; let _ = 2 > 1; let _ = 2 >= 1; }",
    );
}

#[test]
fn logical_operators() {
    ok("fn main() { let _ = true && false; let _ = true || false; }");
}

#[test]
fn comparison_mismatched_types_errors() {
    bad("fn main() { let _ = 1 < true; }");
}

#[test]
fn binary_mismatched_operands_error() {
    bad("fn main() { let _ = 1 + true; }");
}

#[test]
fn unary_neg_on_bool_errors() {
    bad("fn main() { let _ = -true; }");
}

// ---- statements ----

#[test]
fn let_with_type_annotation() {
    ok("fn main() { let x: i32 = 1; let y: bool = x == 1; let _ = y; }");
}

#[test]
fn assignment_statement() {
    ok("fn main() { let mut x = 1; x = 2; x = x + 1; }");
}

#[test]
fn return_statement_with_value() {
    ok("fn f() -> i32 { return 1; } fn main() { let _ = f(); }");
}

#[test]
fn nested_blocks_and_tail() {
    ok("fn main() { let x = { let y = 1; y + 1 }; let _ = x; }");
}

#[test]
fn while_loop_condition() {
    ok("fn main() { let mut x = 0; while x < 3 { x = x + 1; } }");
}

#[test]
fn loop_with_break_value() {
    ok("fn main() { let x = loop { break 1; }; let _ = x; }");
}

#[test]
fn for_loop_over_array() {
    ok("fn main() { let a = [1, 2, 3]; for x in a { let _ = x; } }");
}

#[test]
fn range_for_loop() {
    ok("fn main() { for i in 0..3 { let _ = i; } }");
}

// ---- control flow expressions ----

#[test]
fn if_else_expression() {
    ok("fn main() { let x = if true { 1 } else { 2 }; let _ = x; }");
}

#[test]
fn if_without_else() {
    ok("fn main() { if true { let _ = 1; } }");
}

#[test]
fn match_with_literals_and_wildcard() {
    ok("fn main() { match 1 { 1 => {}, 2 => {}, _ => {} } }");
}

#[test]
fn match_with_guard_compound_expressions() {
    ok(r"
    fn main() {
        let x = 3;
        match x {
            y if { let _ = y; y > 0 && { y < 10 } } => {},
            _ => {}
        }
    }");
}

#[test]
fn match_with_guard_call_and_field() {
    ok(r"
    struct S { v: i32 }
    fn f(s: S) -> i32 { s.v }
    fn main() {
        let s = S { v: 1 };
        match 1 {
            x if f(S { v: x }) > 0 => {},
            _ => {}
        }
    }");
}

#[test]
fn match_with_guard_index_and_arithmetic() {
    ok(r"
    fn main() {
        let a = [1, 2, 3];
        match 1 {
            x if a[x as usize] + 1 > 0 => {},
            _ => {}
        }
    }");
}

#[test]
fn match_with_guard_cast_unary_ref() {
    ok(r"
    fn main() {
        let x = 1;
        match x {
            y if !(y as i64 == 1) && &y == &y => {},
            _ => {}
        }
    }");
}

// ---- aggregate and access expressions ----

#[test]
fn array_and_index() {
    ok("fn main() { let a = [1, 2, 3]; let x = a[0]; let _ = x; }");
}

#[test]
fn tuple_and_index() {
    ok("fn main() { let t = (1, true, 2.0); let a = t.0; let b = t.1; let _ = (a, b); }");
}

#[test]
fn struct_literal_and_field_access() {
    ok("struct P { x: i32, y: i32 } fn main() { let p = P { x: 1, y: 2 }; let _ = p.x + p.y; }");
}

#[test]
fn struct_literal_with_spread() {
    ok(
        "struct P { x: i32, y: i32 } fn main() { let p = P { x: 1, y: 2 }; let q = P { x: 3, ..p }; let _ = q; }",
    );
}

#[test]
fn enum_variant_construction_and_match() {
    ok(r"
    enum E { A, B(i32) }
    fn main() {
        let e = E::B(1);
        match e {
            E::A => {},
            E::B(v) => { let _ = v; }
        }
    }");
}

#[test]
fn cast_expression() {
    ok("fn main() { let x = 1i32 as i64; let y = x as f64; let _ = y; }");
}

#[test]
fn reference_and_deref() {
    ok("fn main() { let x = 1; let r = &x; let y = *r; let _ = y; }");
}

#[test]
fn mutable_reference() {
    ok("fn main() { let mut x = 1; let r = &mut x; *r = 2; }");
}

// ---- functions, generics, methods ----

#[test]
fn generic_function_call() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let _ = id(1); let _ = id(true); }");
}

#[test]
fn fn_pointer_call() {
    ok("fn f(x: i32) -> i32 { x } fn main() { let g = f; let _ = g(1); }");
}

#[test]
fn closure_call() {
    ok("fn main() { let f = |x: i32| x + 1; let _ = f(1); }");
}

#[test]
fn builtin_option_methods() {
    ok("fn main() { let o = Option::Some(5); let _ = o.is_some(); let _ = o.unwrap(); }");
}

#[test]
fn builtin_result_methods() {
    ok(
        "fn main() { let r: Result<i32, i32> = Result::Ok(1); let _ = r.is_ok(); let _ = r.unwrap(); }",
    );
}

#[test]
fn builtin_vec_methods() {
    ok(
        "fn main() { let mut v: Vec<i32> = Vec::new(); v.push(1); let _ = v.len(); let _ = v.pop(); }",
    );
}

#[test]
fn builtin_string_methods() {
    ok(r"fn main() { let s = String::new(); let _ = s.len(); let _ = s.clone(); }");
}

#[test]
fn primitive_clone_method() {
    ok("fn main() { let x = 1; let _ = x.clone(); }");
}

#[test]
fn string_to_string_method() {
    ok("fn main() { let s = String::new(); let _ = s.to_string(); }");
}

#[test]
fn user_trait_method_dispatch() {
    ok(r"
    trait T { fn get(&self) -> i32; }
    struct S { v: i32 }
    impl T for S { fn get(&self) -> i32 { self.v } }
    fn main() { let s = S { v: 1 }; let _ = s.get(); }");
}

#[test]
fn generic_bound_fn_call() {
    ok("fn call<F: Fn() -> i32>(f: F) -> i32 { f() } fn main() { let _ = call(|| 3); }");
}

#[test]
fn associated_consts_of_primitives() {
    ok("fn main() { let _ = i32::MAX; let _ = i8::MIN; let _ = u64::MAX; let _ = f32::INFINITY; }");
}

// ---- try, ranges, async, dyn ----

#[test]
fn try_operator_in_result_fn() {
    ok("fn f(r: Result<i32, i32>) -> Result<i32, i32> { let v = r?; Result::Ok(v) } fn main() {}");
}

#[test]
fn range_expression() {
    ok("fn main() { let a = 0..10; let b = 0..=10; let _ = (a, b); }");
}

#[test]
fn async_fn_and_await() {
    ok(r"
        enum Poll<T> { Ready(T), Pending }
        trait Future {
            type Output;
            fn poll(&mut self) -> Poll<Self::Output>;
        }
        fn block_on<F: Future>(mut f: F) -> F::Output {
            loop {
                match f.poll() {
                    Poll::Ready(v) => return v,
                    Poll::Pending => {}
                }
            }
        }
        async fn f() -> i32 { 1 }
        fn main() -> i32 {
            block_on(f())
        }
    ");
}

#[test]
fn dyn_trait_object() {
    ok(r"
    trait Speak { fn speak(&self) -> i32; }
    struct Dog { n: i32 }
    impl Speak for Dog { fn speak(&self) -> i32 { self.n } }
    fn call_speak(d: Box<dyn Speak>) -> i32 { d.speak() }
    fn main() {}");
}

#[test]
fn gsx_static_element() {
    ok(r#"fn main() { let _view = <p class="greeting">"hello"</p>; }"#);
}

// ---- diagnostics ----

#[test]
fn wrong_argument_type_to_generic_fn() {
    bad("fn f(x: i32) -> i32 { x } fn main() { let _ = f(true); }");
}

#[test]
fn return_type_mismatch_errors() {
    bad("fn f() -> i32 { true } fn main() {}");
}

#[test]
fn if_branch_mismatch_errors() {
    bad("fn main() { let _ = if true { 1 } else { true }; }");
}

#[test]
fn field_on_non_struct_errors() {
    bad("fn main() { let x = 1; let _ = x.nope; }");
}

#[test]
fn missing_method_errors() {
    bad("struct S { v: i32 } fn main() { let s = S { v: 1 }; let _ = s.nope(); }");
}

// ---- patterns ----

#[test]
fn tuple_pattern_destructuring() {
    ok("fn main() { let (a, b) = (1, true); let _ = (a, b); }");
}

#[test]
fn match_tuple_pattern() {
    ok("fn main() { match (1, true) { (a, b) => { let _ = (a, b); } } }");
}

#[test]
fn match_or_pattern() {
    ok("fn main() { match 1 { 1 | 2 => {}, _ => {} } }");
}

#[test]
fn match_range_pattern() {
    ok("fn main() { match 5 { 1..=10 => {}, _ => {} } }");
}

#[test]
fn match_slice_pattern_with_rest() {
    ok(
        "fn main() { let arr = [1, 2, 3]; match arr { [a, b, ..rest] => { let _ = (a, b, rest); }, _ => {} } }",
    );
}

#[test]
fn match_struct_pattern() {
    ok(
        "struct S { a: i32, b: bool } fn main() { let s = S { a: 1, b: true }; match s { S { a, b } => { let _ = (a, b); } } }",
    );
}

#[test]
fn match_enum_pattern_with_binding() {
    ok(r"
    enum E { A(i32), B { x: bool } }
    fn main() {
        let e = E::A(1);
        match e {
            E::A(n) => { let _ = n; }
            E::B { x } => { let _ = x; }
        }
    }");
}

#[test]
fn match_nested_pattern() {
    ok("fn main() { match (1, (2, true)) { (a, (b, c)) => { let _ = (a, b, c); } } }");
}

#[test]
fn match_ref_pattern_and_binding() {
    ok("fn main() { let x = 1; match &x { &y => { let _ = y; } } }");
}

#[test]
fn pattern_type_mismatch_errors() {
    bad("fn main() { let (a, b): (i32, i32) = (1, true); let _ = (a, b); }");
}

#[test]
fn array_pattern_length_mismatch_errors() {
    bad(
        "fn main() { let arr = [1, 2]; match arr { [a, b, c] => { let _ = (a, b, c); }, _ => {} } }",
    );
}

// ---- generics and impls ----

#[test]
fn generic_struct_literal_and_field() {
    ok("struct W<T> { v: T } fn main() { let w = W { v: 1 }; let _ = w.v; }");
}

#[test]
fn generic_impl_method() {
    ok(r"
    struct W<T> { v: T }
    impl<T> W<T> {
        fn get(&self) -> T { self.v }
    }
    fn main() { let w = W { v: 1 }; let _ = w.get(); }");
}

#[test]
fn generic_fn_inferred_from_return() {
    ok("fn id<T>(x: T) -> T { x } fn main() { let x: i32 = id(1); let _ = x; }");
}

#[test]
fn method_call_on_reference() {
    ok(
        "struct S { v: i32 } impl S { fn get(&self) -> i32 { self.v } } fn main() { let s = S { v: 1 }; let r = &s; let _ = r.get(); }",
    );
}

#[test]
fn associated_function_call() {
    ok(
        "struct S { v: i32 } impl S { fn make() -> S { S { v: 1 } } } fn main() { let s = S::make(); let _ = s.v; }",
    );
}

#[test]
fn nested_if_while_loop_break_continue() {
    ok(
        "fn main() { let mut i = 0; while i < 3 { i = i + 1; if i == 2 { continue; } } let mut j = 0; loop { j = j + 1; if j > 2 { break; } } }",
    );
}

#[test]
fn return_in_nested_block() {
    ok("fn f() -> i32 { { return 1; } } fn main() { let _ = f(); }");
}

#[test]
fn const_item_usage() {
    ok("const X: i32 = 1; fn main() { let _ = X; }");
}

#[test]
fn static_item_usage() {
    ok("static X: i32 = 1; fn main() { let _ = X; }");
}

// ---- GSX views ----

#[test]
fn gsx_static_view() {
    ok(r#"fn main() { let _view = <p class="greeting">"hello"</p>; }"#);
}

#[test]
fn gsx_fragment_view() {
    ok(r#"fn main() { let _frag = <><p>"a"</p><p>"b"</p></>; }"#);
}
