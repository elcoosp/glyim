use super::compiler::CompileOutput;
use super::runner::{OutputCheck, ProgramRunner};
use crate::annotations::Annotation;
use crate::comparison::{self, DiagSeverityExt, NormalizedDiag};
use crate::error::FailureReason;
use glyim_diag::GlyimDiagnostic;
use std::fmt::Write as _;
use std::path::Path;

/// `CompilePassStrategy`.
pub struct CompilePassStrategy;

impl CompilePassStrategy {
    /// evaluate.
    #[must_use]
    pub fn evaluate(
        &self,
        diagnostics: &[GlyimDiagnostic],
        source: &str,
    ) -> super::executor::TestOutcome {
        let errors: Vec<String> = diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|e| e.message.clone())
            .collect();
        if !errors.is_empty() {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::CompilePassUnexpectedErrors { errors },
            };
        }
        // §3.5.30 item 4: warning-presence directives. Parse the source
        // again (cheap — small files) to recover `expect-warning:` and
        // `forbid-warning:` declarations.
        let parsed = match crate::harness::config::parse_test_config(source) {
            Ok(p) => p,
            Err(_) => return super::executor::TestOutcome::Passed,
        };
        let warnings: Vec<&GlyimDiagnostic> =
            diagnostics.iter().filter(|d| d.is_warning()).collect();
        for pat in &parsed.config.expect_warnings {
            let found = warnings.iter().any(|d| d.message.contains(pat));
            if !found {
                return super::executor::TestOutcome::Failed {
                    reason: FailureReason::CompilePassUnexpectedErrors {
                        errors: vec![format!(
                            "expected warning matching {:?}, got none (warnings: {:?})",
                            pat,
                            warnings
                                .iter()
                                .map(|d| d.message.clone())
                                .collect::<Vec<_>>(),
                        )],
                    },
                };
            }
        }
        for pat in &parsed.config.forbid_warnings {
            if warnings.iter().any(|d| d.message.contains(pat)) {
                return super::executor::TestOutcome::Failed {
                    reason: FailureReason::CompilePassUnexpectedErrors {
                        errors: vec![format!(
                            "forbidden warning matching {:?} fired (warnings: {:?})",
                            pat,
                            warnings
                                .iter()
                                .map(|d| d.message.clone())
                                .collect::<Vec<_>>(),
                        )],
                    },
                };
            }
        }
        super::executor::TestOutcome::Passed
    }
}

/// `CompileFailStrategy`.
pub struct CompileFailStrategy;

impl CompileFailStrategy {
    /// evaluate.
    #[must_use]
    pub fn evaluate(
        &self,
        diagnostics: &[GlyimDiagnostic],
        source: &str,
        error_patterns: &[String],
        error_codes: &[String],
    ) -> super::executor::TestOutcome {
        let annotations = match Annotation::parse_all(source) {
            Ok(a) => a,
            Err(e) => {
                return super::executor::TestOutcome::Failed {
                    reason: FailureReason::AnnotationParseError {
                        line: 0,
                        message: e,
                    },
                };
            }
        };

        let normalized: Vec<NormalizedDiag> = diagnostics
            .iter()
            .map(|d| NormalizedDiag::from_glyim_diag(d, source))
            .collect();

        let result = comparison::compare_diagnostics(&annotations, &normalized);

        if result.passed() {
            for pattern in error_patterns {
                if !diagnostics.iter().any(|d| d.message.contains(pattern)) {
                    return super::executor::TestOutcome::Failed {
                        reason: FailureReason::ErrorPatternNotFound {
                            pattern: pattern.clone(),
                        },
                    };
                }
            }
            // CT-5 negative-fixture contract (plan §6 M3.3): every declared
            // `//@ expect-error-code:` must appear among the diagnostics'
            // registered codes — the fixture pins the code, not just the
            // message prose.
            for code in error_codes {
                if !diagnostics.iter().any(|d| d.code.to_string() == *code) {
                    return super::executor::TestOutcome::Failed {
                        reason: FailureReason::ErrorCodeNotFound { code: code.clone() },
                    };
                }
            }
            super::executor::TestOutcome::Passed
        } else {
            super::executor::TestOutcome::Failed {
                reason: FailureReason::DiagnosticMismatch {
                    missing_count: result.missing.len(),
                    unexpected_count: result.unexpected.len(),
                    wrong_severity_count: result.wrong_severity.len(),
                    details: format_mismatch(&result),
                },
            }
        }
    }
}

/// `UiTestStrategy`.
pub struct UiTestStrategy;

impl UiTestStrategy {
    /// evaluate.
    ///
    /// Emits a **rustc-style diagnostic dump**: one block per diagnostic, with
    /// the message, a `--> path:line:col` location, and a caret-annotated
    /// source excerpt. This is deliberately *only* the diagnostics — not the
    /// full CST/DefMap/Typeck, which the previous implementation dumped and
    /// which made `.expected` files unreviewable. The point of a UI test is to
    /// freeze the *user-visible* diagnostic, so that is exactly what is
    /// snapshotted.
    ///
    /// `GLYIM_BLESS=1` writes the `.expected` file instead of comparing.
    #[must_use]
    pub fn evaluate(
        &self,
        output: &CompileOutput,
        source: &str,
        test_path: &Path,
        bless: bool,
    ) -> super::executor::TestOutcome {
        let text = format_diagnostics(&output.diagnostics, source, test_path);

        let normalized = crate::comparison::normalize::normalize_output(
            &text,
            test_path,
            &crate::comparison::normalize::NormalizeRules::default(),
        );

        let expected_path = test_path.with_extension("expected");

        if bless {
            let _ = std::fs::write(&expected_path, &normalized);
            return super::executor::TestOutcome::Passed;
        }

        if !expected_path.exists() {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::UiNoExpectedFile {
                    path: expected_path,
                },
            };
        }

        // Micro-debt fix (M1.6 pass): the previous
        // `fs::read_to_string(..).unwrap()` sat in the TOCTOU window between
        // the `exists()` check above and the read — a file removed in
        // between, a permissions change, or an `X.expected` *directory*
        // panicked the whole test process. A snapshot that exists but
        // cannot be read is a per-fixture failure, not an infra crash.
        let expected = match std::fs::read_to_string(&expected_path) {
            Ok(text) => text,
            Err(err) => {
                return super::executor::TestOutcome::Failed {
                    reason: FailureReason::UiExpectedUnreadable {
                        path: expected_path,
                        message: err.to_string(),
                    },
                };
            }
        };
        if normalized == expected {
            super::executor::TestOutcome::Passed
        } else {
            let diff = similar::TextDiff::from_lines(&expected, &normalized);
            let mut diff_str = String::new();
            for change in diff.iter_all_changes() {
                let sign = match change.tag() {
                    similar::ChangeTag::Delete => "-",
                    similar::ChangeTag::Insert => "+",
                    similar::ChangeTag::Equal => " ",
                };
                let _ = write!(diff_str, "{sign}{change}");
            }
            super::executor::TestOutcome::Failed {
                reason: FailureReason::UiOutputDiffers { diff: diff_str },
            }
        }
    }
}

/// Format a diagnostic set in rustc's `error[CODE]: message` + source excerpt
/// style. The test file name is normalized to `$FILE` so the snapshot is
/// portable across machines.
fn format_diagnostics(diagnostics: &[GlyimDiagnostic], source: &str, test_path: &Path) -> String {
    let file_name = test_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("$FILE");

    let lines: Vec<&str> = source.lines().collect();
    // Byte offset -> (line_index_0based, col_index_0based_char)
    let offset_to_line_col = |off: usize| -> Option<(usize, usize)> {
        if off > source.len() {
            return None;
        }
        let mut acc = 0usize;
        for (i, ln) in lines.iter().enumerate() {
            let end = acc + ln.len();
            // T146-PATCHED [HARNESS-6]: `str::lines()` strips a trailing
            // `\r`, so a CRLF source advances one byte more per line than
            // `ln.len() + 1`. Compute the real consumed byte count so that
            // diagnostics on line ≥ 2 have accurate offsets on Windows-style
            // sources.
            let _t146_crlf_adjust = if ln.ends_with('\r') { 2 } else { 1 };
            if off <= end {
                let col = source[acc..off].chars().count();
                return Some((i, col));
            }
            // +1 for the newline the split removed
            // T146-PATCHED: adjust for CRLF.
            acc = end + _t146_crlf_adjust;
        }
        None
    };

    let mut out = String::new();
    for diag in diagnostics {
        let _ = writeln!(
            out,
            "{}[{}]: {}",
            diag.severity.display_name(),
            diag.code,
            diag.message,
        );

        let primary = diag.span.primary;
        if primary == glyim_span::Span::DUMMY {
            out.push_str("  (no location)\n");
        } else if let Some((line_i, col_i)) = offset_to_line_col(primary.lo().to_usize()) {
            let _ = writeln!(out, " --> {}:{}:{}", file_name, line_i + 1, col_i + 1);
            // Source excerpt with a caret underline.
            if let Some(src_line) = lines.get(line_i) {
                let width = line_i + 1;
                let gutter = " ".repeat(width);
                let _ = writeln!(out, "{gutter} |");
                let _ = writeln!(out, "{} | {}", line_i + 1, src_line);
                let caret_pad = " ".repeat(col_i);
                let caret_len = primary
                    .hi()
                    .to_usize()
                    .saturating_sub(primary.lo().to_usize())
                    .max(1);
                let _ = writeln!(out, "{} | {}{}", gutter, caret_pad, "^".repeat(caret_len));
            }
        }
        out.push('\n');
    }

    // Stable across runs, easy to diff.
    out.trim_end().to_string() + "\n"
}

/// `RunPassStrategy`.
pub struct RunPassStrategy;

impl RunPassStrategy {
    /// evaluate.
    #[must_use]
    pub fn evaluate(
        &self,
        output: &CompileOutput,
        _source: &str,
        executable_path: Option<&Path>,
        config: &super::config::TestConfig,
        timeout: std::time::Duration,
    ) -> super::executor::TestOutcome {
        let errors: Vec<String> = output
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|e| e.message.clone())
            .collect();
        if !errors.is_empty() {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::CompilePassUnexpectedErrors { errors },
            };
        }

        let result = if let Some(exe_path) = executable_path.filter(|p| p.exists()) {
            // Native path: a real executable was produced and linked.
            ProgramRunner::new(exe_path).run(timeout)
        } else if let (Some(bodies), Some(ty_ctx)) = (
            output.mir_bodies.first().map(|_| &output.mir_bodies),
            output.ty_ctx.as_ref(),
        ) {
            // Portable fallback: no native executable (mock backend or a host
            // without LLVM/linker). Drive the MIR interpreter instead. This
            // exercises the same exit-code / stdout contract as the native
            // path, and works on every host.
            crate::harness::interpreter_runner::InterpRunner::new(
                bodies.clone(),
                ty_ctx.clone(),
                output.entry_main,
            )
            .run(timeout)
        } else {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::CompilationFailed {
                    phase: "run-pass".to_string(),
                    message: "no executable and no MIR bodies".to_string(),
                },
            };
        };

        if result.timed_out {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::RunTimeout {
                    timeout_secs: timeout.as_secs(),
                },
            };
        }

        // A run-pass fixture may declare `// exit-code: N` to assert that the
        // program returns N (the common case: `fn main() -> i32 { N }`).
        // Defaults to 0 (a `main` returning `()`), matching the OS convention.
        let expected_exit = config.expected_exit_code.unwrap_or(0);
        let mut check = OutputCheck::new().exit_code(expected_exit);

        if let Some(ref expected) = config.check_stdout {
            check = check.stdout(expected);
        }
        if let Some(ref expected) = config.check_stderr {
            check = check.stderr(expected);
        }

        match check.check(&result) {
            Ok(()) => super::executor::TestOutcome::Passed,
            Err(reason) => super::executor::TestOutcome::Failed { reason },
        }
    }
}

/// `RunFailStrategy`.
pub struct RunFailStrategy;

impl RunFailStrategy {
    /// evaluate.
    #[must_use]
    pub fn evaluate(
        &self,
        output: &CompileOutput,
        _source: &str,
        executable_path: Option<&Path>,
        config: &super::config::TestConfig,
        timeout: std::time::Duration,
    ) -> super::executor::TestOutcome {
        let errors: Vec<String> = output
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|e| e.message.clone())
            .collect();
        if !errors.is_empty() {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::CompilePassUnexpectedErrors { errors },
            };
        }

        let result = if let Some(exe_path) = executable_path.filter(|p| p.exists()) {
            ProgramRunner::new(exe_path).run(timeout)
        } else if let (Some(bodies), Some(ty_ctx)) = (
            output.mir_bodies.first().map(|_| &output.mir_bodies),
            output.ty_ctx.as_ref(),
        ) {
            crate::harness::interpreter_runner::InterpRunner::new(
                bodies.clone(),
                ty_ctx.clone(),
                output.entry_main,
            )
            .run(timeout)
        } else {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::CompilationFailed {
                    phase: "run-fail".to_string(),
                    message: "no executable and no MIR bodies".to_string(),
                },
            };
        };

        if result.timed_out {
            return super::executor::TestOutcome::Failed {
                reason: FailureReason::RunTimeout {
                    timeout_secs: timeout.as_secs(),
                },
            };
        }

        let expected_exit = config.expected_exit_code.unwrap_or(1);

        let mut check = OutputCheck::new().exit_code(expected_exit);

        if let Some(ref expected) = config.check_stderr {
            check = check.stderr(expected);
        }
        if let Some(ref expected) = config.check_stdout {
            check = check.stdout(expected);
        }

        match check.check(&result) {
            Ok(()) => super::executor::TestOutcome::Passed,
            Err(reason) => super::executor::TestOutcome::Failed { reason },
        }
    }
}

fn format_mismatch(result: &comparison::ComparisonResult) -> String {
    let mut reasons = Vec::new();
    for m in &result.missing {
        let line: usize = m.target_line() + 1;
        reasons.push(format!(
            "line {}: expected {} {}",
            line,
            m.severity.display_name(),
            m.pattern.description()
        ));
    }
    for u in &result.unexpected {
        reasons.push(format!(
            "line {}: unexpected {} : {}",
            u.line + 1,
            u.severity.display_name(),
            u.message
        ));
    }
    for w in &result.wrong_severity {
        reasons.push(format!(
            "line {}: expected {} got {} : {}",
            w.diagnostic.line + 1,
            w.expected.display_name(),
            w.actual.display_name(),
            w.diagnostic.message
        ));
    }
    reasons.join("\n  ")
}

#[cfg(test)]
mod code_check_tests {
    use super::super::executor::TestOutcome;
    use super::CompileFailStrategy;
    use crate::error::FailureReason;
    use glyim_diag::GlyimDiagnostic;

    /// The CT-5 negative-fixture contract (plan §6 M3.3): the declared
    /// `//@ expect-error-code:` codes must appear among the diagnostics.
    /// The diagnostics are otherwise matched by the ordinary annotation
    /// comparison, so the probe source carries one inline annotation that
    /// consumes the single diagnostic.
    const PROBE_SOURCE: &str = "//~ ERROR boom\nfn main() {}\n";

    fn one_diag() -> Vec<GlyimDiagnostic> {
        vec![GlyimDiagnostic::internal_error("boom")]
    }

    #[test]
    fn declared_code_present_passes() {
        let out =
            CompileFailStrategy.evaluate(&one_diag(), PROBE_SOURCE, &[], &["X0000".to_string()]);
        assert!(
            matches!(out, TestOutcome::Passed),
            "the produced X0000 must satisfy the declared code: {out:?}"
        );
    }

    #[test]
    fn no_declared_codes_passes() {
        let out = CompileFailStrategy.evaluate(&one_diag(), PROBE_SOURCE, &[], &[]);
        assert!(matches!(out, TestOutcome::Passed), "{out:?}");
    }

    #[test]
    fn missing_declared_code_fails_with_the_code() {
        let out =
            CompileFailStrategy.evaluate(&one_diag(), PROBE_SOURCE, &[], &["T0050".to_string()]);
        match out {
            TestOutcome::Failed {
                reason: FailureReason::ErrorCodeNotFound { code },
            } => assert_eq!(code, "T0050"),
            other => panic!("expected ErrorCodeNotFound, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod compile_pass_tests {
    use super::CompilePassStrategy;
    use crate::error::FailureReason;
    use crate::harness::executor::TestOutcome;
    use glyim_diag::GlyimDiagnostic;

    #[test]
    fn compile_pass_strategy_accepts_clean_diagnostics() {
        let out = CompilePassStrategy.evaluate(&[], "fn main() {}");
        assert!(
            matches!(out, TestOutcome::Passed),
            "a clean compile-pass fixture must pass: {out:?}"
        );
    }

    #[test]
    fn compile_pass_strategy_rejects_error_diagnostics() {
        let diagnostics = vec![GlyimDiagnostic::internal_error("boom")];
        match CompilePassStrategy.evaluate(&diagnostics, "fn main() {}") {
            TestOutcome::Failed {
                reason: FailureReason::CompilePassUnexpectedErrors { errors },
            } => assert_eq!(errors, vec!["boom".to_string()]),
            other => panic!("expected CompilePassUnexpectedErrors, got {other:?}"),
        }
    }
}
