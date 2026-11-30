use crate::AnalysisDatabase;
use crate::database::{FileMap, SourceMap};
use glyim_span::FileId;
use lsp_types::{RenameParams, TextEdit, WorkspaceEdit};
use std::str::FromStr;

/// Fallback used when the reference graph has no entries for `symbol_name`.
///
/// Lexes `source` and emits a `TextEdit` for every `SyntaxKind::Ident` token
/// whose text equals `symbol_name`. Crucially this skips occurrences inside
/// `StringLit`/`CharLit` tokens and comments (which the lexer excludes from
/// the token stream as trivia), so a name that also appears in a string
/// literal or comment is never corrupted.
///
/// Per Phase 8.2 (unstub-5) this is no longer the *primary* rename path — the
/// reference graph is authoritative for ordinary expressions. It is retained
/// as a production safety net for symbols the graph misses (e.g. variables
/// used only inside a macro call, which `lower_expr` currently drops — the
/// fallback/graph agreement is pinned by `rename_tests`).
pub(crate) fn rename_text_fallback(
    sm: &SourceMap,
    file_id: FileId,
    symbol_name: &str,
    new_name: &str,
) -> Option<Vec<TextEdit>> {
    let source = sm.source();
    let lexed = glyim_frontend::lexer::lex(source, file_id);
    let mut edits = Vec::new();
    for tok in &lexed.tokens {
        if tok.kind == glyim_syntax::SyntaxKind::Ident
            && tok.text.as_str() == symbol_name
            && let Some(((start_line, start_col), (end_line, end_col))) =
                sm.span_to_position(tok.span.lo().to_usize(), tok.span.hi().to_usize())
        {
            edits.push(TextEdit {
                range: lsp_types::Range {
                    start: lsp_types::Position {
                        line: start_line as u32,
                        character: start_col as u32,
                    },
                    end: lsp_types::Position {
                        line: end_line as u32,
                        character: end_col as u32,
                    },
                },
                new_text: new_name.to_string(),
            });
        }
    }
    if edits.is_empty() { None } else { Some(edits) }
}

/// `rename_symbol`.
pub fn rename_symbol(
    db: &AnalysisDatabase,
    file_map: &FileMap,
    params: &RenameParams,
) -> Option<WorkspaceEdit> {
    use lsp_types::{Position, Range, Uri, WorkspaceEdit};
    use rustc_hash::FxHashMap;
    use url::Url;

    let uri = &params.text_document_position.text_document.uri;
    let path = Url::parse(uri.as_str()).ok()?.to_file_path().ok()?;
    let file_id = file_map.get_by_path(&path)?;
    let source_maps = db.source_maps.read();

    let sm = source_maps.get(&file_id)?;
    let pos = params.text_document_position.position;
    let offset = sm.line_col_to_offset(pos.line as usize, pos.character as usize)?;
    let source = sm.source();

    // Find symbol name at cursor (byte-offset, char-boundary-safe; INF-12).
    let symbol_name = crate::navigation::identifier_at_offset(source, offset)?;
    let symbol_name = symbol_name.as_str();

    // Primary path: use the reference graph. Per Phase 8.2 (unstub-5) this
    // graph is the authoritative rename source for ordinary expressions.
    // NOTE: macro-call arguments are NOT yet lowered into the HIR body (the
    // frontend drops `MacroCall` exprs in `lower_expr`), so a variable used
    // only inside a `println!(...)`-style invocation is absent from the graph.
    // The text fallback below is therefore retained as a safety net for those
    // cases (tracked gap — see KNOWN_GAPS.md). It is no longer the primary
    // path; we only reach it when the graph has no entries for the symbol.
    let ref_graph = db.reference_graph.read();

    let references = ref_graph.find_references(symbol_name);
    if !references.is_empty() {
        // T129-PATCHED [LSP-5]: scope-aware filtering. Determine the
        // reference the cursor points at (its span contains `offset`).
        // If that reference is NOT item-level (i.e. it's a local,
        // parameter, field, or variant), rename only refs sharing the
        // same `owner_item_id` — otherwise a local `x` in one function
        // would rename unrelated `x`s in every other function that
        // shares the name. Item-level names (free fns, structs, enums)
        // stay global so cross-module renames work as before.
        let cursor_ref = references.iter().find(|r| {
            !r.span.is_dummy()
                && r.file_id == file_id
                && r.span.lo().to_usize() <= offset
                && offset < r.span.hi().to_usize()
        });
        let scope_owner: Option<u32> = match cursor_ref {
            Some(r) if !r.is_item_level => r.owner_item_id,
            _ => None,
        };

        // We have semantic references, use them.
        let mut changes: FxHashMap<Uri, Vec<TextEdit>> = FxHashMap::default();

        for r in references {
            // T129: if the cursor landed on a scoped reference, filter
            // out any ref with a different owner.
            if let Some(owner) = scope_owner {
                if r.owner_item_id != Some(owner) {
                    continue;
                }
            }
            // T053-PATCHED-RENAME [LSP-4]: skip references with a
            // DUMMY span (0..0). `walk_pattern` currently records
            // `for`/closure/match pattern bindings with `Span::DUMMY`
            // because HIR `Pat` has no span yet; renaming such a ref
            // would insert the new name at file position 0:0 and
            // corrupt the document. The real fix is to add span
            // storage to `Pat`, tracked as a follow-up.
            if r.span.is_dummy() {
                continue;
            }
            if let Some(ref_path) = file_map.path(r.file_id)
                && let Ok(ref_url) = Url::from_file_path(ref_path)
            {
                let ref_uri = Uri::from_str(ref_url.as_ref()).ok()?;
                if let Some(sm_ref) = source_maps.get(&r.file_id)
                    && let Some(((start_line, start_col), (end_line, end_col))) =
                        sm_ref.span_to_position(r.span.lo().to_usize(), r.span.hi().to_usize())
                {
                    let range = Range {
                        start: Position {
                            line: start_line as u32,
                            character: start_col as u32,
                        },
                        end: Position {
                            line: end_line as u32,
                            character: end_col as u32,
                        },
                    };
                    let edit = TextEdit {
                        range,
                        new_text: params.new_name.clone(),
                    };
                    changes.entry(ref_uri).or_default().push(edit);
                }
            }
        }
        if changes.is_empty() {
            return None;
        }
        return Some(WorkspaceEdit {
            // CT-9 M3.9: Fx-built map collected into the lsp-types std field at
            // the wire boundary (the only std-map materialisation here).
            changes: Some(changes.into_iter().collect()),
            ..Default::default()
        });
    }

    // Fallback: text-based search within the current file only. Lex first and
    // only replace `Ident` tokens (string/char literals and comments are
    // skipped automatically by the lexer). Reached only when the reference
    // graph had no entries for `symbol_name` (e.g. a symbol used solely inside
    // a macro call, which the HIR lowering currently drops — tracked gap).
    let edits = rename_text_fallback(sm, file_id, symbol_name, &params.new_name)?;
    let mut changes = FxHashMap::default();

    changes.insert(uri.clone(), edits);
    Some(WorkspaceEdit {
        // CT-9 M3.9: Fx-built map collected into the lsp-types std field at
        // the wire boundary (the only std-map materialisation here).
        changes: Some(changes.into_iter().collect()),
        ..Default::default()
    })
}
