use crate::folding::provide_folding_ranges;
use crate::tests::test_utils::setup_test_db;
use lsp_types::{FoldingRangeParams, TextDocumentIdentifier};

#[test]
fn test_folding_ranges_for_braces() {
    let source = r"fn main() {
    let x = 1;
}
";
    let (db, _file_map, uri, _file_id) = setup_test_db(source, "/test/main.g");
    let params = FoldingRangeParams {
        text_document: TextDocumentIdentifier { uri },
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        partial_result_params: lsp_types::PartialResultParams::default(),
    };
    let ranges = provide_folding_ranges(&db, &params);
    assert!(ranges.is_some());
    let ranges = ranges.unwrap();
    assert_eq!(ranges.len(), 1);
    let range = &ranges[0];
    assert_eq!(range.start_line, 0);
    assert_eq!(range.start_character, Some(10));
    assert_eq!(range.end_line, 2);
    assert_eq!(range.end_character, Some(0));
    assert_eq!(range.kind, Some(lsp_types::FoldingRangeKind::Region));
}

#[test]
fn folding_none_for_unknown_document() {
    use lsp_types::Uri;
    use std::str::FromStr;

    let source = "fn main() {\n    let x = 1;\n}\n";
    let (db, _file_map, _uri, _file_id) = setup_test_db(source, "/test/folding_known.g");
    let params = FoldingRangeParams {
        text_document: TextDocumentIdentifier {
            uri: Uri::from_str("file:///test/folding_never_opened.g").unwrap(),
        },
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        partial_result_params: lsp_types::PartialResultParams::default(),
    };
    assert!(
        provide_folding_ranges(&db, &params).is_none(),
        "folding for a document the server never opened answers null"
    );
}

#[test]
fn folding_none_for_brace_free_source() {
    let source = "let x = 1;\n";
    let (db, _file_map, uri, _file_id) = setup_test_db(source, "/test/folding_no_braces.g");
    let params = FoldingRangeParams {
        text_document: TextDocumentIdentifier { uri },
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        partial_result_params: lsp_types::PartialResultParams::default(),
    };
    assert!(
        provide_folding_ranges(&db, &params).is_none(),
        "a brace-free document has no foldable ranges"
    );
}
