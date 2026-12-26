//! Mutation-hardening tests (RG-08).
//!
//! Each block pins a parser/lexer boundary the mutation tool found the
//! frontend suite had left unobserved: the whole fragment-kind validator,
//! malformed meta paths that must be refused without panicking, generic
//! `<`-lookahead (nested/`>>`/trivia cases and comparisons that are not
//! generic args), labeled loops of both label forms, else-if and sibling
//! expression depth accounting, struct-literal shorthand/rest/trivia paths,
//! byte literals, and the contextual keywords the lexer table carries.

use crate::lexer::lex;
use crate::{parse_to_syntax, try_parse_fragment};
use glyim_span::FileId;
use glyim_syntax::SyntaxKind;

fn parse_clean(src: &str) -> crate::ParseResult {
    let result = parse_to_syntax(src, FileId::BOGUS);
    assert!(
        result.diagnostics.is_empty(),
        "expected a clean parse of {src:?}, got {:?}",
        result.diagnostics
    );
    result
}

#[test]
fn expr_fragment_accepts_expressions_and_rejects_non_expressions() {
    assert!(try_parse_fragment("expr", "1 + 2").is_some());
    assert!(try_parse_fragment("expr", "foo.bar()").is_some());
    assert!(try_parse_fragment("expr", "if x { 1 } else { 2 }").is_some());
    assert!(try_parse_fragment("expr", "1; 2;").is_none());
    assert!(try_parse_fragment("expr", "fn g() {}").is_none());
    assert!(try_parse_fragment("expr", "let x = 1; let y = 2;").is_none());
}

#[test]
fn stmt_fragment_accepts_one_statement_and_rejects_others() {
    assert!(try_parse_fragment("stmt", "let x = 1;").is_some());
    assert!(try_parse_fragment("stmt", "foo();").is_some());
    assert!(try_parse_fragment("stmt", "1 + 2; 3;").is_none());
    assert!(try_parse_fragment("stmt", "let x = 1; let y = 2;").is_none());
    assert!(try_parse_fragment("stmt", "fn g() {}").is_none());
}

#[test]
fn block_fragment_requires_braces_and_a_block() {
    assert!(try_parse_fragment("block", "{ }").is_some());
    assert!(try_parse_fragment("block", "{ let x = 1; }").is_some());
    assert!(try_parse_fragment("block", "x").is_none());
    assert!(try_parse_fragment("block", "fn g() {}").is_none());
}

#[test]
fn ty_fragment_accepts_each_type_shape() {
    for ty in [
        "i32",
        "Vec<u8>",
        "&str",
        "(i32, u8)",
        "fn(i32) -> i32",
        "[u8; 4]",
        "*const u8",
        "dyn Trait",
        "!",
        "[u8]",
        "impl Trait",
        "_",
    ] {
        assert!(
            try_parse_fragment("ty", ty).is_some(),
            "{ty:?} should be a valid :ty fragment"
        );
    }
    assert!(try_parse_fragment("ty", "1 + 2").is_none());
}

#[test]
fn pat_fragment_accepts_each_pattern_shape() {
    for pat in ["x", "_", "1..2", "(a, b)", "S { x, y }", "A | B", "[a, b]"] {
        assert!(
            try_parse_fragment("pat", pat).is_some(),
            "{pat:?} should be a valid :pat fragment"
        );
    }
    assert!(try_parse_fragment("pat", "1 + 2").is_none());
}

#[test]
fn item_fragment_accepts_one_item_and_rejects_non_items() {
    assert!(try_parse_fragment("item", "fn f() {}").is_some());
    assert!(try_parse_fragment("item", "struct S;").is_some());
    assert!(try_parse_fragment("item", "enum E { A }").is_some());
    assert!(try_parse_fragment("item", "impl S {}").is_some());
    assert!(try_parse_fragment("item", "1 + 2").is_none());
    assert!(try_parse_fragment("item", "fn f() {} fn g() {}").is_none());
}

#[test]
fn meta_fragment_edge_cases_are_rejected_without_panicking() {
    assert!(try_parse_fragment("meta", "foo::").is_none());
    assert!(try_parse_fragment("meta", "attr(a").is_none());
    assert!(try_parse_fragment("meta", "attr(a b)").is_none());
    assert!(try_parse_fragment("meta", "foo::bar::baz").is_some());
    assert!(try_parse_fragment("meta", "attr(a)").is_some());
    assert!(try_parse_fragment("meta", "attr(a, b)").is_some());
}

#[test]
fn vis_fragment_rejects_malformed_pub_group() {
    assert!(try_parse_fragment("vis", "pub x crate)").is_none());
    assert!(try_parse_fragment("vis", "pub (crate)").is_some());
    assert!(try_parse_fragment("vis", "pub(crate) x").is_none());
}

#[test]
fn nested_generic_value_paths_parse_cleanly() {
    parse_clean("fn f() { let v = Vec<u8>::new(); }");
    parse_clean("fn f() { let v = Vec<Vec<u8>>::new(); }");
    parse_clean("fn f() { let v = Vec<Vec<Vec<u8>>>::new(); }");
    parse_clean("fn f() { let v = Vec< u8 > :: new(); }");
    parse_clean("fn f() { let v = Vec</*c*/u8>::new(); }");
}

#[test]
fn comparisons_are_not_generic_argument_lists() {
    parse_clean("fn f() { let b = a < c; }");
    parse_clean("fn f() { let b = (a < b) && (c > d); }");
    parse_clean("fn f() { let b = a < b; let c = Vec<u8>::new(); }");
    parse_clean("fn f() { g(a < b); }");
}

#[test]
fn labeled_loops_parse_cleanly_for_both_label_forms() {
    parse_clean("fn main() { 'outer: loop { break 'outer; } }");
    parse_clean("fn main() { 'w: while true { continue 'w; } }");
    parse_clean("fn main() { 'f: for x in xs { break 'f; } }");
    parse_clean("fn main() { lbl: loop { break; } }");
    parse_clean("fn main() { lbl: while true { break; } }");
}

#[test]
fn else_if_chains_are_depth_bounded_not_a_crash() {
    let mut src = String::from("fn main() { if true { } ");
    for _ in 0..300 {
        src.push_str("else if true { } ");
    }
    src.push('}');
    let result = parse_to_syntax(&src, FileId::BOGUS);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("nested too deeply")),
        "expected a depth diagnostic for a 300-deep else-if chain; got: {:?}",
        result.diagnostics
    );
    let shallow = format!(
        "fn main() {{ if true {{ }} {} }}",
        "else if true { } ".repeat(20)
    );
    parse_clean(&shallow);
}

#[test]
fn many_shallow_sibling_expressions_do_not_trip_the_depth_guard() {
    let mut src = String::from("fn main() { ");
    for _ in 0..400 {
        src.push_str("x; ");
    }
    src.push('}');
    parse_clean(&src);
}

#[test]
fn many_shallow_sibling_blocks_do_not_trip_the_depth_guard() {
    let mut src = String::from("fn main() { ");
    for _ in 0..400 {
        src.push_str("{} ");
    }
    src.push('}');
    parse_clean(&src);
}

#[test]
fn struct_literal_shorthand_rest_and_trivia_parse_cleanly() {
    parse_clean("fn f() { let s = S { a: 1, b: 2 }; }");
    parse_clean("fn f() { let a = 1; let s = S { a }; }");
    parse_clean("fn f() { let s = S { a : 1 }; }");
    parse_clean("fn f() { let s = S { a: 1, ..base }; }");
    parse_clean("fn f() { let s = S { ..base }; }");
    parse_clean("fn f() { let s = S { a: 1, .. }; }");
}

#[test]
fn byte_literals_lex_as_one_token() {
    for (src, _expected) in [
        ("b'x'", "b'x'"),
        ("b\"hi\"", "b\"hi\""),
        ("B'a'", "B'a'"),
        ("b'\\n'", "b'\\n'"),
    ] {
        let result = lex(src, FileId::BOGUS);
        assert!(
            result.diagnostics.is_empty(),
            "byte literal {src:?} should lex cleanly: {:?}",
            result.diagnostics
        );
        assert_eq!(result.tokens.len(), 1, "{src:?} should be one token");
        assert_eq!(result.tokens[0].kind, SyntaxKind::ByteLit);
        assert_eq!(result.tokens[0].text, src);
    }
    let bare = lex("b", FileId::BOGUS);
    assert_eq!(bare.tokens[0].kind, SyntaxKind::Ident);
    let unterminated = lex("b'", FileId::BOGUS);
    assert!(!unterminated.tokens.is_empty());
}

#[test]
fn contextual_keywords_lex_to_their_keyword_kinds() {
    let result = lex("move async await macro", FileId::BOGUS);
    let kinds: Vec<_> = result.tokens.iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SyntaxKind::KwMove,
            SyntaxKind::KwAsync,
            SyntaxKind::KwAwait,
            SyntaxKind::KwMacro,
        ]
    );
}

#[test]
fn item_macro_invocations_and_paths_parse_cleanly() {
    parse_clean("include!(\"x\");");
    parse_clean("include!(\"x\")");
    parse_clean("foo!();");
    let bare = parse_to_syntax("foo;", FileId::BOGUS);
    assert!(
        !bare.diagnostics.is_empty(),
        "a bare path at item position is not an item"
    );
}

#[test]
fn fn_modifiers_are_disambiguated_from_const_items() {
    parse_clean("const fn f() {}");
    parse_clean("async fn f() {}");
    parse_clean("const X: i32 = 1;");
    parse_clean("static X: i32 = 1;");
    parse_clean("static mut X: i32 = 1;");
    parse_clean("const _: i32 = 1;");
    parse_clean("type T = i32;");
    parse_clean("mod m { fn f() {} }");
    parse_clean("mod m;");
}

#[test]
fn many_shallow_sibling_gsx_elements_do_not_trip_the_depth_guard() {
    let mut body = String::from("<div>");
    for _ in 0..300 {
        body.push_str("<a/>");
    }
    body.push_str("</div>");
    parse_clean(&format!("fn __g() {{ {body} }}"));
}

#[test]
fn gsx_nesting_boundary_is_at_128_and_129_is_still_clean() {
    let depth = 129;
    let mut body = "<a>".repeat(depth);
    body.push_str(&"</a>".repeat(depth));
    parse_clean(&format!("fn __g() {{ {body} }}"));

    let too_deep = 300;
    let mut deep_body = "<a>".repeat(too_deep);
    deep_body.push_str(&"</a>".repeat(too_deep));
    let result = parse_to_syntax(&format!("fn __g() {{ {deep_body} }}"), FileId::BOGUS);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("GSX element nested too deeply")),
        "300-deep GSX must be rejected with a depth diagnostic"
    );
}

#[test]
fn gsx_nested_fragment_and_mismatched_close_tag() {
    parse_clean("fn __g() { <> <span/> </> }");
    let mismatched = parse_to_syntax("fn f() { <a></b> }", FileId::BOGUS);
    assert!(
        mismatched
            .diagnostics
            .iter()
            .any(|d| d.message.contains("mismatched closing tag")),
        "mismatched closing tag must be diagnosed: {:?}",
        mismatched.diagnostics
    );
}

#[test]
fn extern_forms_parse_cleanly() {
    parse_clean("extern \"C\" fn foo() {}");
    parse_clean("extern \"C\" { fn foo(); }");
    parse_clean("extern { fn f(); }");
    parse_clean("extern crate foo;");
    parse_clean("extern crate foo as bar;");
}

#[test]
fn many_shallow_sibling_unary_expressions_do_not_trip_the_depth_guard() {
    let mut src = String::from("fn main() { ");
    for _ in 0..400 {
        src.push_str("let _ = !x; ");
    }
    src.push('}');
    parse_clean(&src);
}

#[test]
fn attribute_forms_parse_cleanly() {
    parse_clean("#[test] fn f() {}");
    parse_clean("#[derive(Debug, Clone)] struct S;");
    parse_clean("#[cfg(all(a, b))] fn f() {}");
    parse_clean("#[path::to::attr] fn f() {}");
    parse_clean("#[a(b = 1, c)] fn f() {}");
    let unbalanced = parse_to_syntax("#[a(] fn f() {}", FileId::BOGUS);
    assert!(
        !unbalanced.diagnostics.is_empty(),
        "an unbalanced attribute list must be diagnosed"
    );
}

#[test]
fn visibility_forms_parse_cleanly() {
    parse_clean("pub fn f() {}");
    parse_clean("pub(crate) fn f() {}");
    parse_clean("pub(super) fn f() {}");
    parse_clean("pub(self) fn f() {}");
    parse_clean("pub(in path::to::x) fn f() {}");
    parse_clean("pub(crate) struct S;");
    parse_clean("pub(crate) enum E { A }");
    parse_clean("pub(crate) trait T {}");
    parse_clean("pub(crate) const X: i32 = 1;");
    parse_clean("pub(crate) type A = i32;");
    parse_clean("pub(crate) mod m {}");
}

#[test]
fn token_tree_delimiters_parse_cleanly_in_macros() {
    parse_clean("foo!(a, b);");
    parse_clean("foo![a, b];");
    parse_clean("foo! { a; b }");
    parse_clean("foo!();");
    parse_clean("foo!(a (b [c {d}]) );");
}

#[test]
fn fn_forms_parse_cleanly() {
    parse_clean("pub fn f() {}");
    parse_clean("pub(crate) fn f(a: i32, b: u8) -> i32 { a }");
    parse_clean("unsafe fn f() {}");
    parse_clean("const fn f() {}");
    parse_clean("async fn f() {}");
    parse_clean("extern \"C\" fn f() {}");
    parse_clean("fn f<T>(x: T) -> T { x }");
    parse_clean("fn f<T: Copy + Clone>(x: T) -> T { x }");
    parse_clean("fn f() where T: Copy {}");
}

#[test]
fn struct_enum_trait_impl_forms_parse_cleanly() {
    parse_clean("struct S;");
    parse_clean("struct S(i32, u8);");
    parse_clean("struct S { a: i32 }");
    parse_clean("struct S<T> { a: T }");
    parse_clean("enum E { A }");
    parse_clean("enum E { A, B(i32), C { x: u8 } }");
    parse_clean("trait T {}");
    parse_clean("unsafe trait T {}");
    parse_clean("pub unsafe trait T {}");
    parse_clean("trait T: A + B {}");
    parse_clean("impl S {}");
    parse_clean("impl T for S {}");
    parse_clean("unsafe impl T for S {}");
    parse_clean("unsafe impl Send for S {}");
    parse_clean("impl<T> S<T> {}");
}

#[test]
fn range_and_closure_forms_parse_cleanly() {
    parse_clean("fn f() { let r = ..5; }");
    parse_clean("fn f() { let r = ..=5; }");
    parse_clean("fn f() { let r = ..; }");
    parse_clean("fn f() { let r = 1..5; }");
    parse_clean("fn f() { let r = 1..=5; }");
    parse_clean("fn f() { let c = move || 1; }");
    parse_clean("fn f() { let c = move |x| x; }");
    parse_clean("fn f() { let c = || 1; }");
    parse_clean("fn f() { let c = |x, y| x; }");
}

#[test]
fn malformed_sources_never_panic_and_round_trip_losslessly() {
    for src in [
        "fn",
        "struct",
        "fn f(",
        "#[",
        "impl",
        "trait",
        "enum",
        "if",
        "let",
        "fn f() -> Vec<Vec<u8>>",
        "fn f() { Vec<Vec<u8>> }",
    ] {
        let result = parse_to_syntax(src, FileId::BOGUS);
        assert_eq!(
            result.root.text().to_string(),
            src,
            "parse tree must round-trip the source text for {src:?}"
        );
    }
}

#[test]
fn attribute_nesting_and_visibility_path_parse_cleanly() {
    parse_clean("#[a(b(c))] fn f() {}");
    parse_clean("#[a([b, c])] fn f() {}");
    parse_clean("#[a({ x })] fn f() {}");
    parse_clean("pub(x) fn f() {}");
    parse_clean("#[a(B)] fn f() {}");
}

#[test]
fn for_loops_parse_cleanly_inside_and_outside_gsx() {
    parse_clean("fn f() { for x in xs { } }");
    parse_clean("fn f() { for x in 0..10 { } }");
    parse_clean("fn __g() { <ul>{for item in s.history.iter() { <li>\"x\"</li> }} </ul> }");
    parse_clean(
        "fn __g() { <ul>{for item in s.history.iter() by item.id { <li>\"x\"</li> }} </ul> }",
    );
}

#[test]
fn ptr_types_with_binders_and_extern_abi_parse_cleanly() {
    parse_clean("fn f(x: extern \"C\" fn(*mut u8) -> i32) {}");
    parse_clean("fn f(x: for<'a> fn(&'a i32) -> &'a i32) {}");
    parse_clean("fn f(x: for<'a, 'b> fn(&'a i32, &'b i32)) {}");
}

#[test]
fn nested_and_rest_patterns_parse_cleanly() {
    parse_clean("fn f() { let ((a, b), c) = x; }");
    parse_clean("fn f() { let [a, ..rest] = xs; }");
    parse_clean("fn f() { let (a, ..) = t; }");
    parse_clean("fn f() { let (a, .., b) = t; }");
}

#[test]
fn return_and_jump_statements_parse_cleanly() {
    parse_clean("fn f() { return 1; }");
    parse_clean("fn f() { return; }");
    parse_clean("fn f() { loop { break; } }");
    parse_clean("fn f() { loop { continue; } }");
    parse_clean("fn f() { loop { break 1; } }");
    parse_clean("fn f() { let c = move || 1; }");
    parse_clean("fn f() { move || 1; }");
    parse_clean("fn __g() { <div/> }");
}
