use crate::parser::parse_to_syntax;
use glyim_span::FileId;
use glyim_syntax::SyntaxNode;
use glyim_test::snapshot_cst;

fn parse(source: &str) -> SyntaxNode {
    parse_to_syntax(source, FileId::from_usize(0)).root
}

#[test]
fn test_cst_roundtrip_with_split_shr() {
    for source in [
        "fn static for for>=>>",
        "fn f<T>>",
        "impl for>>\n ",
        "fn f<T>>\n ",
    ] {
        assert_eq!(
            parse(source).to_string(),
            source,
            "CST round-trip must preserve every `>` split from `>>`"
        );
    }
}

#[test]
fn test_nested_generic_shift_gt() {
    let source = "struct S<A<B<C>>>;";
    snapshot_cst("nested_generic_shift_gt", source);
}

#[test]
fn test_type_arg_list_with_shift_gt() {
    let source = "fn foo<A<B<C>>>() {}";
    snapshot_cst("fn_type_arg_shift_gt", source);
}
