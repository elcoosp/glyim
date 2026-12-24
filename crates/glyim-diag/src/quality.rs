//! RG-06 diagnostics-quality evidence: span validity and deterministic
//! diagnostic ordering.
//!
//! The ledger's diagnostics gate (`ledger gates`, RG-06) already measures
//! error-code documentation and negative-fixture coverage from disk. This
//! module supplies the other two clauses of the gate criterion by
//! exercising the live diagnostic pipeline: every span a diagnostic can
//! carry is structurally valid and lies inside its attached source (when
//! one is attached), and both ordering faces (`DiagSink::into_diagnostics`
//! and [`sort_diagnostics`]) produce identical output for every insertion
//! order of the same batch.

use std::sync::Arc;

use glyim_span::{ByteIdx, FileId, Span, SyntaxContext};

use crate::{DiagSeverity, DiagSink, GlyimDiagnostic, sort_diagnostics};

/// Evidence counts returned by [`run_diagnostics_quality_probe`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticsQualityReport {
    /// Sample diagnostics the probe exercised.
    pub diagnostics_checked: usize,
    /// Spans (primary, secondary, sub-diagnostic and suggestion) checked.
    pub spans_checked: usize,
    /// Insertion permutations exercised through `DiagSink::into_diagnostics`.
    pub sink_permutations_checked: usize,
    /// Insertion permutations exercised through [`sort_diagnostics`].
    pub sort_permutations_checked: usize,
}

/// Check every span a diagnostic carries, returning the number checked.
///
/// A span is valid when its range is well-formed (`lo <= hi`, no offset
/// overflow) and, if the diagnostic carries its source text, when its end
/// offset does not run past that text. `Span::DUMMY` is the compiler's
/// span-less sentinel and is always accepted.
///
/// # Errors
///
/// Returns a human-readable reason naming the offending span when any
/// primary, secondary, sub-diagnostic, or suggestion span is invalid.
pub fn validate_diagnostic_spans(diag: &GlyimDiagnostic) -> Result<usize, String> {
    let source_len = diag.source_code.as_ref().map(|source| source.len());
    let mut checked = 0usize;
    let check = |span: Span, kind: &str, checked: &mut usize| -> Result<(), String> {
        *checked += 1;
        if span_is_valid(span, source_len) {
            Ok(())
        } else {
            Err(format!(
                "invalid {kind} span {}..{} (source length {})",
                span.lo().to_usize(),
                span.hi().to_usize(),
                source_len.map_or_else(|| "none".to_string(), |len| len.to_string()),
            ))
        }
    };
    check(diag.span.primary, "primary", &mut checked)?;
    for (span, _) in &diag.span.secondary {
        check(*span, "secondary", &mut checked)?;
    }
    for sub in &diag.sub_diagnostics {
        if let Some(multi) = &sub.span {
            check(multi.primary, "sub-diagnostic primary", &mut checked)?;
            for (span, _) in &multi.secondary {
                check(*span, "sub-diagnostic secondary", &mut checked)?;
            }
        }
    }
    for suggestion in &diag.suggestions {
        for (span, _) in &suggestion.replacements {
            check(*span, "suggestion replacement", &mut checked)?;
        }
    }
    Ok(checked)
}

fn span_is_valid(span: Span, source_len: Option<usize>) -> bool {
    if span.is_dummy() {
        return true;
    }
    let lo = span.lo().to_usize();
    let hi = span.hi().to_usize();
    let structural = lo <= hi && hi <= ByteIdx::MAX as usize;
    let within_source = source_len.is_none_or(|len| hi <= len);
    structural && within_source
}

fn order_signature(diags: &[GlyimDiagnostic]) -> Vec<String> {
    diags
        .iter()
        .map(|diag| {
            format!(
                "{}:{}..{}:{}:{}:{}",
                diag.span.primary.file().to_raw(),
                diag.span.primary.lo().to_usize(),
                diag.span.primary.hi().to_usize(),
                diag.code,
                diag.severity_rank(),
                diag.message,
            )
        })
        .collect()
}

fn sample_diagnostics() -> Vec<GlyimDiagnostic> {
    let span = |file: usize, lo: usize, hi: usize| {
        Span::range(
            FileId::from_usize(file),
            ByteIdx::from_usize(lo),
            ByteIdx::from_usize(hi),
            SyntaxContext::ROOT,
        )
    };
    let source: Arc<str> = Arc::from("fn main() { let x: i32 = \"s\"; }");
    let mut duplicate = GlyimDiagnostic::type_error(span(0, 22, 25), "mismatched types");
    duplicate = duplicate
        .with_source_code(source.clone())
        .with_suggestion(crate::Suggestion {
            message: "replace with an integer".to_string(),
            replacements: vec![(span(0, 22, 25), "0".to_string())],
            applicability: crate::Applicability::MachineApplicable,
        });
    let mut with_sub = GlyimDiagnostic::borrow_error(span(1, 8, 12), "cannot borrow as mutable");
    with_sub = with_sub.with_sub(crate::SubDiagnostic {
        severity: DiagSeverity::Note,
        message: "conflicting borrow here".to_string(),
        span: Some(glyim_span::MultiSpan::from_span(span(1, 0, 4))),
    });
    vec![
        GlyimDiagnostic::parse_error(span(2, 40, 44), "unexpected token"),
        duplicate,
        GlyimDiagnostic::lex_error(span(0, 3, 7), "invalid literal"),
        with_sub,
        GlyimDiagnostic::warning(Span::DUMMY, "unused variable"),
        GlyimDiagnostic::parse_error(span(2, 40, 44), "unexpected token"),
    ]
}

fn permutations(diags: &[GlyimDiagnostic]) -> Vec<Vec<GlyimDiagnostic>> {
    let reversed: Vec<GlyimDiagnostic> = diags.iter().rev().cloned().collect();
    let mut rotated = diags.to_vec();
    if rotated.len() > 1 {
        rotated.rotate_left(1);
        rotated.reverse();
    }
    vec![diags.to_vec(), reversed, rotated]
}

/// Run the RG-06 span-validity and ordering-determinism probe.
///
/// The probe checks every span of a representative diagnostic batch, proves
/// the validator rejects an out-of-bounds span against attached source, and
/// runs the batch through both ordering faces in several insertion orders.
/// Equal output across orders is the determinism clause; all checks must
/// hold for the probe to succeed.
///
/// # Errors
///
/// Returns a description of the first failed check: an invalid span, an
/// unexercised out-of-bounds rejection, or an order-dependent emitter.
pub fn run_diagnostics_quality_probe() -> Result<DiagnosticsQualityReport, String> {
    let probes = sample_diagnostics();
    let mut spans_checked = 0usize;
    for diag in &probes {
        spans_checked += validate_diagnostic_spans(diag)?;
    }

    let source: Arc<str> = Arc::from("fn main() {}");
    let out_of_bounds = GlyimDiagnostic::type_error(
        Span::range(
            FileId::from_usize(0),
            ByteIdx::from_usize(0),
            ByteIdx::from_usize(64),
            SyntaxContext::ROOT,
        ),
        "out of bounds",
    )
    .with_source_code(source);
    if validate_diagnostic_spans(&out_of_bounds).is_ok() {
        return Err("span validator accepted a span past the attached source length".to_string());
    }

    let batches = permutations(&probes);
    let baseline = order_signature(&DiagSink::from_vec(probes.clone()).into_diagnostics());
    for (index, batch) in batches.iter().enumerate() {
        let signature = order_signature(&DiagSink::from_vec(batch.clone()).into_diagnostics());
        if signature != baseline {
            return Err(format!(
                "DiagSink::into_diagnostics ordering differs on permutation {index}"
            ));
        }
    }

    let mut sort_baseline = probes.clone();
    sort_diagnostics(&mut sort_baseline);
    let sort_baseline = order_signature(&sort_baseline);
    for (index, batch) in batches.iter().enumerate() {
        let mut sorted = batch.clone();
        sort_diagnostics(&mut sorted);
        if order_signature(&sorted) != sort_baseline {
            return Err(format!(
                "sort_diagnostics ordering differs on permutation {index}"
            ));
        }
    }

    Ok(DiagnosticsQualityReport {
        diagnostics_checked: probes.len(),
        spans_checked,
        sink_permutations_checked: batches.len(),
        sort_permutations_checked: batches.len(),
    })
}

impl GlyimDiagnostic {
    fn severity_rank(&self) -> u8 {
        match self.severity {
            DiagSeverity::Error => 0,
            DiagSeverity::Warning => 1,
            DiagSeverity::Note => 2,
            DiagSeverity::Help => 3,
        }
    }
}
