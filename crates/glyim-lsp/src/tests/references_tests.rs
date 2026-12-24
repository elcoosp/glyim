use crate::AnalysisDatabase;
use crate::database::FileMap;
use crate::navigation::find_references;
use crate::reference_graph::{AccessKind, Reference, ReferenceGraph, ReferenceKind};
use glyim_span::{ByteIdx, Span, SyntaxContext};
use lsp_types::Position;
use lsp_types::Uri;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use url::Url;

fn setup_test_db_with_references() -> (Arc<AnalysisDatabase>, FileMap, PathBuf) {
    let db = Arc::new(AnalysisDatabase::new());
    let mut file_map = FileMap::new();
    let path = PathBuf::from("/test/main.gly");
    let file_id = file_map.get_or_create(&path);

    // Build a reference graph manually for testing
    let mut graph = ReferenceGraph::new();
    let span = Span::range(
        file_id,
        ByteIdx::from_usize(0),
        ByteIdx::from_usize(5),
        SyntaxContext::ROOT,
    );
    let def_ref = Reference {
        file_id,
        span,
        is_definition: true,
        kind: ReferenceKind::Definition,
        access: AccessKind::Read,

        def_id: None,

        owner_item_id: None,
        is_item_level: false,
    };
    let use_ref = Reference {
        file_id,
        span,
        is_definition: false,
        kind: ReferenceKind::Call,
        access: AccessKind::Read,

        def_id: None,

        owner_item_id: None,
        is_item_level: false,
    };
    graph.insert_test_reference("foo", def_ref);
    graph.insert_test_reference("foo", use_ref);

    // Create a source map for the file so that get_symbol_name_at_position works
    let source_map = crate::database::SourceMap::new(file_id, "fn foo() { foo(); }".to_string());
    db.source_maps.write().insert(file_id, source_map);
    *db.reference_graph.write() = graph;

    (db, file_map, path)
}

#[test]
fn find_references_returns_locations() {
    let (db, file_map, path) = setup_test_db_with_references();
    let params = lsp_types::ReferenceParams {
        text_document_position: lsp_types::TextDocumentPositionParams {
            text_document: lsp_types::TextDocumentIdentifier {
                uri: Uri::from_str(
                    &Uri::from_str(Url::from_file_path(&path).unwrap().as_ref())
                        .unwrap()
                        .to_string(),
                )
                .unwrap(),
            },
            position: Position {
                line: 0,
                character: 3,
            }, // Position on "foo"
        },
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        partial_result_params: lsp_types::PartialResultParams::default(),
        context: lsp_types::ReferenceContext {
            include_declaration: true,
        },
    };
    let result = find_references(&db, &file_map, &params);
    assert!(result.is_some());
    let locations = result.unwrap();
    assert_ne!(locations, [] as [lsp_types::Location; 0]);
}

fn reference_params(uri: Uri, line: u32, character: u32) -> lsp_types::ReferenceParams {
    lsp_types::ReferenceParams {
        text_document_position: lsp_types::TextDocumentPositionParams {
            text_document: lsp_types::TextDocumentIdentifier { uri },
            position: Position { line, character },
        },
        work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        partial_result_params: lsp_types::PartialResultParams::default(),
        context: lsp_types::ReferenceContext {
            include_declaration: true,
        },
    }
}

#[test]
fn find_references_none_for_unknown_document() {
    let (db, file_map, _path) = setup_test_db_with_references();
    let uri = Uri::from_str("file:///test/references_never_opened.gly").unwrap();
    assert!(
        find_references(&db, &file_map, &reference_params(uri, 0, 3)).is_none(),
        "references for a document the server never opened answers null"
    );
}

#[test]
fn find_references_none_off_any_recorded_symbol() {
    let (db, file_map, path) = setup_test_db_with_references();
    let uri = Uri::from_str(
        &Uri::from_str(Url::from_file_path(&path).unwrap().as_ref())
            .unwrap()
            .to_string(),
    )
    .unwrap();
    // Position 0,0 sits on `fn`, which has no reference graph entry.
    assert!(
        find_references(&db, &file_map, &reference_params(uri, 0, 0)).is_none(),
        "references for a symbol without a graph entry answers null"
    );
}
