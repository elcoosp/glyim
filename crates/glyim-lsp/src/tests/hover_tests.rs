use crate::hover::provide_hover;
use crate::{AnalysisDatabase, DefinitionLocation, SymbolInfo, SymbolKind, TypeSignature};
use glyim_span::{ByteIdx, Span, SyntaxContext};
use lsp_types::Uri;
use lsp_types::*;
use std::path::PathBuf;
use std::str::FromStr;
use url::Url;

fn get_test_path(filename: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(filename);
    path
}

#[test]
fn hover_shows_type_signature_and_doc() {
    let analysis = AnalysisDatabase::new();
    let path = get_test_path("test.g");
    let file_id = {
        let mut file_map = analysis.file_map.write();
        file_map.get_or_create(&path)
    };
    let span = Span::range(
        file_id,
        ByteIdx::ZERO,
        ByteIdx::from_usize(10),
        SyntaxContext::ROOT,
    );
    let source_map = crate::SourceMap::new(
        file_id,
        "fn add(a: i32, b: i32) -> i32 { a + b }".to_string(),
    );
    analysis.source_maps.write().insert(file_id, source_map);

    let sym = SymbolInfo {
        name: "add".to_string(),
        kind: SymbolKind::Function,
        definition: DefinitionLocation { file_id, span },
        type_signature: Some(TypeSignature {
            params: vec![
                ("a".to_string(), "i32".to_string()),
                ("b".to_string(), "i32".to_string()),
            ],
            receiver_type: None,
            return_type: Some("i32".to_string()),
            generic_params: vec![],
        }),
        is_pub: true,
        documentation: Some("Adds two numbers".to_string()),
    };
    analysis
        .symbol_index
        .write()
        .insert_test_symbol(file_id, sym);

    let file_map_guard = analysis.file_map.read();
    let file_map = &*file_map_guard;

    let params = HoverParams {
        text_document_position_params: TextDocumentPositionParams {
            text_document: TextDocumentIdentifier {
                uri: Uri::from_str(
                    &Uri::from_str(Url::from_file_path(&path).unwrap().as_ref())
                        .unwrap()
                        .to_string(),
                )
                .unwrap(),
            },
            position: Position {
                line: 0,
                character: 4,
            },
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
    };
    let hover = provide_hover(&analysis, file_map, &params);
    assert!(hover.is_some());
    let content = &hover.unwrap().contents;
    if let HoverContents::Markup(markup) = content {
        assert!(markup.value.contains("fn add(a: i32, b: i32) -> i32"));
        assert!(markup.value.contains("Adds two numbers"));
    } else {
        panic!("Expected Markup content");
    }
}

// Plan §22.5: the hover must include a definition-preview source snippet
// (the lines covering the symbol's definition span).
#[test]
fn hover_includes_definition_preview() {
    let analysis = AnalysisDatabase::new();
    let path = get_test_path("test_preview.g");
    let file_id = {
        let mut file_map = analysis.file_map.write();
        file_map.get_or_create(&path)
    };
    let source =
        "fn add(a: i32, b: i32) -> i32 { a + b }\nfn sub(x: i32, y: i32) -> i32 { x - y }\n"
            .to_string();
    // Definition span covers the whole `add` declaration line (0..39 bytes,
    // exclusive of the trailing newline at index 39).
    let span = Span::range(
        file_id,
        ByteIdx::ZERO,
        ByteIdx::from_usize(39),
        SyntaxContext::ROOT,
    );
    let source_map = crate::SourceMap::new(file_id, source);
    analysis.source_maps.write().insert(file_id, source_map);

    let sym = SymbolInfo {
        name: "add".to_string(),
        kind: SymbolKind::Function,
        definition: DefinitionLocation { file_id, span },
        type_signature: Some(TypeSignature {
            params: vec![
                ("a".to_string(), "i32".to_string()),
                ("b".to_string(), "i32".to_string()),
            ],
            receiver_type: None,
            return_type: Some("i32".to_string()),
            generic_params: vec![],
        }),
        is_pub: true,
        documentation: Some("Adds two numbers".to_string()),
    };
    analysis
        .symbol_index
        .write()
        .insert_test_symbol(file_id, sym);

    let file_map_guard = analysis.file_map.read();
    let file_map = &*file_map_guard;

    let params = HoverParams {
        text_document_position_params: TextDocumentPositionParams {
            text_document: TextDocumentIdentifier {
                uri: Uri::from_str(
                    &Uri::from_str(Url::from_file_path(&path).unwrap().as_ref())
                        .unwrap()
                        .to_string(),
                )
                .unwrap(),
            },
            position: Position {
                line: 0,
                character: 0,
            },
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
    };
    let hover = provide_hover(&analysis, file_map, &params);
    let markup = match hover.expect("hover should be present").contents {
        HoverContents::Markup(m) => m,
        _ => panic!("Expected Markup content"),
    };
    // Definition preview must contain the source of the `add` declaration and
    // must NOT leak the unrelated `sub` line.
    assert!(
        markup
            .value
            .contains("fn add(a: i32, b: i32) -> i32 { a + b }"),
        "{}",
        markup.value
    );
    assert!(
        !markup.value.contains("fn sub("),
        "preview leaked unrelated line: {}",
        markup.value
    );
}

fn hover_params(uri: Uri, line: u32, character: u32) -> HoverParams {
    HoverParams {
        text_document_position_params: TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri },
            position: Position { line, character },
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
    }
}

#[test]
fn hover_none_for_unknown_document() {
    let (analysis, _file_map, _uri, _file_id) =
        crate::tests::test_utils::setup_test_db("fn main() {}", "/test/hover_known.g");
    let file_map = crate::database::FileMap::new();
    let uri = Uri::from_str("file:///test/hover_never_opened.g").unwrap();
    assert!(
        provide_hover(&analysis, &file_map, &hover_params(uri, 0, 0)).is_none(),
        "hover for a document the server never opened answers null"
    );
}

#[test]
fn hover_none_off_any_symbol() {
    let source = "fn add(a: i32, b: i32) -> i32 { a + b }";
    let (analysis, file_map, uri, file_id) =
        crate::tests::test_utils::setup_test_db(source, "/test/hover_off_symbol.g");
    let span = Span::range(
        file_id,
        ByteIdx::ZERO,
        ByteIdx::from_usize(10),
        SyntaxContext::ROOT,
    );
    analysis.symbol_index.write().insert_test_symbol(
        file_id,
        SymbolInfo {
            name: "add".to_string(),
            kind: SymbolKind::Function,
            definition: DefinitionLocation { file_id, span },
            type_signature: Some(TypeSignature {
                params: vec![],
                receiver_type: None,
                return_type: None,
                generic_params: vec![],
            }),
            is_pub: true,
            documentation: Some("Adds two numbers".to_string()),
        },
    );
    // The symbol spans bytes 0..10; byte 30 sits on the body, off any symbol.
    assert!(
        provide_hover(&analysis, &file_map, &hover_params(uri, 0, 30)).is_none(),
        "hover off any recorded symbol answers null"
    );
}
