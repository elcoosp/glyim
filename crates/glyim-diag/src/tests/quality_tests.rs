use crate::*;
use glyim_span::{ByteIdx, FileId, Span, SyntaxContext};
use std::sync::Arc;

fn span(file: usize, lo: usize, hi: usize) -> Span {
    Span::range(
        FileId::from_usize(file),
        ByteIdx::from_usize(lo),
        ByteIdx::from_usize(hi),
        SyntaxContext::ROOT,
    )
}

#[test]
fn validate_spans_accepts_in_bounds_and_dummy_spans() {
    let source: Arc<str> = Arc::from("let x = 1;");
    let in_bounds = GlyimDiagnostic::type_error(span(0, 0, 5), "bad").with_source_code(source);
    assert_eq!(validate_diagnostic_spans(&in_bounds), Ok(1));
    let dummy = GlyimDiagnostic::warning(Span::DUMMY, "no location");
    assert_eq!(validate_diagnostic_spans(&dummy), Ok(1));
}

#[test]
fn validate_spans_rejects_a_span_past_the_attached_source() {
    let source: Arc<str> = Arc::from("let x = 1;");
    let out_of_bounds = GlyimDiagnostic::type_error(span(0, 0, 64), "bad").with_source_code(source);
    let err = validate_diagnostic_spans(&out_of_bounds).expect_err("out-of-bounds span is invalid");
    assert!(err.contains("invalid primary span"), "{err}");
}

#[test]
fn validate_spans_checks_secondary_sub_and_suggestion_spans() {
    let source: Arc<str> = Arc::from("let x = 1;");
    let mut diag = GlyimDiagnostic::type_error(span(0, 0, 3), "bad").with_source_code(source);
    diag.span
        .secondary
        .push((span(0, 4, 6), "here".to_string()));
    assert_eq!(validate_diagnostic_spans(&diag), Ok(2));
    diag = diag.with_sub(SubDiagnostic {
        severity: DiagSeverity::Note,
        message: "note".to_string(),
        span: Some(MultiSpan::from_span(span(0, 7, 8))),
    });
    assert_eq!(validate_diagnostic_spans(&diag), Ok(3));
    let bad_suggestion = diag.with_suggestion(Suggestion {
        message: "fix".to_string(),
        replacements: vec![(span(0, 0, 99), "0".to_string())],
        applicability: Applicability::MachineApplicable,
    });
    let err =
        validate_diagnostic_spans(&bad_suggestion).expect_err("suggestion span is out of range");
    assert!(err.contains("suggestion replacement"), "{err}");
}

#[test]
fn ordering_is_deterministic_across_insertion_orders() {
    let diags = vec![
        GlyimDiagnostic::type_error(span(2, 8, 10), "c"),
        GlyimDiagnostic::type_error(span(0, 0, 5), "a"),
        GlyimDiagnostic::warning(span(1, 3, 4), "b"),
    ];
    let mut reversed = diags.clone();
    reversed.reverse();
    let first = DiagSink::from_vec(diags).into_diagnostics();
    let second = DiagSink::from_vec(reversed).into_diagnostics();
    let key = |diags: &[GlyimDiagnostic]| {
        diags
            .iter()
            .map(|d| {
                (
                    d.span.primary.file().to_raw(),
                    d.span.primary.lo().to_usize(),
                    d.message.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(key(&first), key(&second));
    assert_eq!(
        key(&first),
        vec![
            (0, 0, "a".to_string()),
            (1, 3, "b".to_string()),
            (2, 8, "c".to_string())
        ]
    );
}

#[test]
fn quality_probe_reports_span_and_ordering_evidence() {
    let report = run_diagnostics_quality_probe().expect("quality probe passes");
    assert!(report.diagnostics_checked > 0);
    assert!(report.spans_checked >= report.diagnostics_checked);
    assert!(report.sink_permutations_checked >= 2);
    assert!(report.sort_permutations_checked >= 2);
}
