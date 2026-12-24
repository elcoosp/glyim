use crate::formatting::format_document;
use crate::tests::test_utils::setup_test_db;
use lsp_types::{DocumentFormattingParams, FormattingOptions, TextDocumentIdentifier};

#[test]
fn test_format_document() {
    let source = "fn main(){let x=1;}";
    let expected = "fn main(){\n    let x=1;\n}\n";
    let (db, _file_map, uri, _file_id) = setup_test_db(source, "/test/main.g");
    let params = DocumentFormattingParams {
        text_document: TextDocumentIdentifier { uri: uri.clone() },
        options: FormattingOptions::default(),
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
    };
    let edits = format_document(&db, &params);
    assert!(edits.is_some());
    let edits = edits.unwrap();
    assert_eq!(edits.len(), 1);
    let edit = &edits[0];
    assert_eq!(edit.new_text, expected);
    // Verify range covers the whole document
    assert_eq!(edit.range.start.line, 0);
    assert_eq!(edit.range.start.character, 0);
    // source has 1 line, so end line should be 1 (0-indexed exclusive end)
    assert_eq!(edit.range.end.line, 1);
    assert_eq!(edit.range.end.character, 0);
}

#[test]
fn format_document_already_formatted_answers_none() {
    let source = "fn main() {\n    let x = 1;\n}\n";
    let (db, _file_map, uri, _file_id) = setup_test_db(source, "/test/format_clean.g");
    let params = DocumentFormattingParams {
        text_document: TextDocumentIdentifier { uri },
        options: FormattingOptions::default(),
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
    };
    assert!(
        format_document(&db, &params).is_none(),
        "an already-formatted document answers null (no edit churn)"
    );
}

#[test]
fn format_document_unknown_document_answers_none() {
    use lsp_types::Uri;
    use std::str::FromStr;

    let (db, _file_map, _uri, _file_id) = setup_test_db("fn main(){}", "/test/format_known.g");
    let params = DocumentFormattingParams {
        text_document: TextDocumentIdentifier {
            uri: Uri::from_str("file:///test/format_never_opened.g").unwrap(),
        },
        options: FormattingOptions::default(),
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
    };
    assert!(
        format_document(&db, &params).is_none(),
        "formatting for a document the server never opened answers null"
    );
}
