use super::collector::TestCollector;
use super::config::TestMode;
use super::executor::TestExecutor;
use super::reporter::TestReporter;
use crate::error::TestDiscoveryError;
use std::path::PathBuf;

/// `TestRunner`.
pub struct TestRunner {
    root: PathBuf,
    mode_override: Option<TestMode>,
    parallel: bool,
    filter: Option<String>,
    max_concurrent: usize,
    use_pipeline: bool,
}

impl TestRunner {
    /// new.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            mode_override: None,
            parallel: true,
            filter: None,
            max_concurrent: 8,
            use_pipeline: true,
        }
    }
    /// mode.
    #[must_use]
    pub fn mode(mut self, mode: TestMode) -> Self {
        self.mode_override = Some(mode);
        self
    }
    /// parallel.
    #[must_use]
    pub fn parallel(mut self, yes: bool) -> Self {
        self.parallel = yes;
        self
    }
    /// filter.
    #[must_use]
    pub fn filter(mut self, f: impl Into<String>) -> Self {
        self.filter = Some(f.into());
        self
    }
    /// `max_concurrent`.
    #[must_use]
    pub fn max_concurrent(mut self, n: usize) -> Self {
        self.max_concurrent = n;
        self
    }
    /// `frontend_only`.
    #[must_use]
    pub fn frontend_only(mut self) -> Self {
        self.use_pipeline = false;
        self
    }

    /// build.
    pub fn build(self) -> Result<TestPlan, TestDiscoveryError> {
        let collector = TestCollector::new(&self.root);
        let mut tests = collector.collect(self.filter.as_deref(), self.mode_override)?;
        if let Some(slice) = resolve_fixture_slice(std::env::var(FIXTURES_ENV).ok().as_deref())? {
            tests.retain(|test| {
                let path = super::evidence::hermetic_fixture_path(&test.path);
                slice.contains(&path)
            });
        }
        Ok(TestPlan {
            tests,
            parallel: self.parallel,
            max_concurrent: self.max_concurrent,
            use_pipeline: self.use_pipeline,
            bless: resolve_bless_flag(
                std::env::var("CI").ok().as_deref(),
                std::env::var("GLYIM_BLESS").ok().as_deref(),
            ),
            no_skip: resolve_no_skip_flag(std::env::var("GLYIM_TEST_NO_SKIP").ok().as_deref()),
            verbose: std::env::var("GLYIM_TEST_SHOW_OUTPUT").is_ok(),
        })
    }
}

/// Resolve the `GLYIM_BLESS` flag with a CI safety gate (TEST-6).
///
/// `GLYIM_BLESS=1` tells the UI-test harness to *overwrite* the
/// `.expected` snapshot files instead of comparing against them, and to
/// report `Passed` for every fixture it rewrote (`strategy.rs`
/// `UiTestStrategy::evaluate`). That is the right behavior for a local
/// re-bless after an intentional diagnostic change, and a **hazard in
/// CI**: a stale or accidental `GLYIM_BLESS` in the CI environment would
/// turn every snapshot mismatch into a silent rewrite, so the job would
/// pass while discarding regressions.
///
/// This helper centralises the decision so it is testable without
/// touching the process environment. Contract:
///
///   * `CI` unset, `GLYIM_BLESS` unset  -> `false` (compare mode)
///   * `CI` unset, `GLYIM_BLESS` set    -> `true`  (local bless)
///   * `CI` set,   `GLYIM_BLESS` unset  -> `false` (compare mode)
///   * `CI` set,   `GLYIM_BLESS` set    -> **panic** — refuse to bless
///     in CI; the caller must unset one or the other
///
/// The panic (rather than a silent `false`) is deliberate: a
/// misconfigured CI job should fail loudly with an actionable message,
/// not quietly stop blessing and leave the user wondering why their
/// snapshots didn't update. `CI`'s presence is checked with `.is_some()`
/// so any non-empty value counts, matching how GitHub Actions / GitLab /
/// Circle set it.
fn resolve_bless_flag(ci: Option<&str>, bless: Option<&str>) -> bool {
    let bless_requested = bless.is_some();
    let in_ci = ci.is_some();
    assert!(
        !(bless_requested && in_ci),
        "GLYIM_BLESS is set but CI is also set: refusing to bless              snapshots in CI. `GLYIM_BLESS=1` rewrites `.expected` files              and reports every fixture as passing, which would silently              hide regressions. Unset GLYIM_BLESS for the CI run (or, for              a deliberate re-bless, run locally with CI unset)."
    );
    bless_requested
}

/// TEST-3: resolve `GLYIM_TEST_NO_SKIP`. When set, a fixture whose
/// declared needs are unmet (`needs-llvm`, `only-target`) produces a
/// hard failure instead of a silent `Ignored` — CI coverage, not a pass
/// pretending to be one.
fn resolve_no_skip_flag(no_skip: Option<&str>) -> bool {
    no_skip.is_some()
}

/// Environment variable naming a fixture-slice manifest (see
/// [`resolve_fixture_slice`]).
pub const FIXTURES_ENV: &str = "GLYIM_TEST_FIXTURES";

/// Optional fixture slice: `GLYIM_TEST_FIXTURES` names a manifest file
/// listing repo-relative fixture paths (one per line, `#` comments and blank
/// lines ignored). When set, only the listed fixtures are collected, so a
/// corpus test can run a representative slice of the corpus — the RG-19
/// platform-matrix jobs use it to bound the corpus to the fixtures that
/// cover the registry's core features. An unreadable or empty manifest is a
/// loud configuration error, never a silently empty run.
fn resolve_fixture_slice(
    raw: Option<&str>,
) -> Result<Option<std::collections::BTreeSet<String>>, TestDiscoveryError> {
    let Some(path) = raw else {
        return Ok(None);
    };
    let manifest = PathBuf::from(path);
    let text =
        std::fs::read_to_string(&manifest).map_err(|err| TestDiscoveryError::InvalidConfig {
            path: manifest.clone(),
            message: format!("{FIXTURES_ENV}={path}: cannot read manifest: {err}"),
        })?;
    let slice: std::collections::BTreeSet<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect();
    if slice.is_empty() {
        return Err(TestDiscoveryError::InvalidConfig {
            path: manifest,
            message: format!("{FIXTURES_ENV}={path}: manifest lists no fixtures"),
        });
    }
    Ok(Some(slice))
}

/// `TestPlan`.
pub struct TestPlan {
    /// `Struct`.
    pub tests: Vec<std::sync::Arc<super::collector::DiscoveredTest>>,
    /// `Struct`.
    pub parallel: bool,
    /// Upper bound on fixtures compiled or run in parallel.
    pub max_concurrent: usize,
    /// Run fixtures through the full pipeline compiler (vs frontend-only).
    pub use_pipeline: bool,
    /// `Struct`.
    pub bless: bool,
    /// TEST-3: unmet needs become hard failures.
    pub no_skip: bool,
    /// `Struct`.
    pub verbose: bool,
}

/// `ExecutionResult`.
pub struct ExecutionResult {
    /// `Struct`.
    pub results: Vec<super::executor::TestResult>,
    /// `Struct`.
    pub summary: TestSummary,
}

impl TestPlan {
    /// execute.
    #[must_use]
    pub fn execute(self) -> ExecutionResult {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .try_init();

        if self.tests.is_empty() {
            eprintln!("no test files found");
            return ExecutionResult {
                results: Vec::new(),
                summary: TestSummary::default(),
            };
        }

        eprintln!("running {} tests", self.tests.len());

        let executor = TestExecutor::new(
            self.bless,
            self.no_skip,
            self.max_concurrent,
            self.use_pipeline,
        );
        let results = if self.parallel {
            executor.run_parallel(&self.tests)
        } else {
            executor.run_sequential(&self.tests)
        };

        let reporter = TestReporter::new(self.verbose);
        let summary = reporter.report(&results);

        // M1.5: emit readiness-ledger evidence (JSONL, one record per
        // fixture) when GLYIM_TEST_EVIDENCE names a path. Hermetic and
        // byte-deterministic by construction (see harness::evidence).
        if let Ok(path) = std::env::var(super::evidence::EVIDENCE_ENV) {
            let backend = executor.backend();
            let records: Vec<super::evidence::EvidenceRecord> = results
                .iter()
                .map(|result| {
                    let opt =
                        super::evidence::opt_level_from_flags(&result.test.config.compile_flags);
                    super::evidence::EvidenceRecord::from_result(result, backend, opt)
                })
                .collect();
            emit_evidence(&path, &records);
        }

        ExecutionResult { results, summary }
    }

    /// run.
    pub fn run(self) {
        let result = self.execute();
        if result.summary.failed > 0 {
            let failed_names: Vec<_> = result
                .results
                .iter()
                .filter(|r| matches!(r.outcome, super::executor::TestOutcome::Failed { .. }))
                .map(|r| format!("{} [{}]", r.test.name, r.revision))
                .collect();
            assert!(
                result.summary.failed == 0,
                "{} tests FAILED: {}\n\
                 Run with GLYIM_TEST_SHOW_OUTPUT=1 for details.",
                result.summary.failed,
                failed_names.join(", ")
            );
        }
    }
}

#[derive(Clone, Debug, Default)]
/// `TestSummary`.
pub struct TestSummary {
    /// `Struct`.
    pub total: usize,
    /// `Struct`.
    pub passed: usize,
    /// `Struct`.
    pub failed: usize,
    /// `Struct`.
    pub ignored: usize,
}

/// Writes evidence records to `path`, failing the run loudly on error.
///
/// A run that asked for evidence (`GLYIM_TEST_EVIDENCE` set) but could
/// not persist it must not pass silently: the old `eprintln!` seam was
/// captured by libtest and invisible, so a relative path resolved
/// against the package-root test cwd produced no file at all while the
/// corpus test stayed green (nightly full-suite, 2026-12-11). The
/// assertion makes a wrong path a test failure at the phase edge instead.
fn emit_evidence(path: &str, records: &[super::evidence::EvidenceRecord]) {
    let written = super::evidence::write_evidence(std::path::Path::new(path), records);
    assert!(
        written.is_ok(),
        "failed to write evidence to {path}: {:?}",
        written.as_ref().err()
    );
    if let Ok(bytes) = written {
        eprintln!("evidence written to {path} ({bytes} bytes)");
    }
}

#[cfg(test)]
mod emit_evidence_tests {
    use super::emit_evidence;

    #[test]
    fn emit_evidence_panics_when_the_file_cannot_be_written() {
        // Witness for the 2026-12-11 nightly loss: a relative
        // GLYIM_TEST_EVIDENCE path whose parent does not exist under the
        // test process cwd errored here but was swallowed by eprintln.
        let result = std::panic::catch_unwind(|| {
            emit_evidence("/nonexistent-dir-for-glyim-evidence/evidence.jsonl", &[]);
        });
        assert!(
            result.is_err(),
            "an unwritable evidence path must fail the run, not pass silently"
        );
    }

    #[test]
    fn emit_evidence_writes_when_the_parent_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("evidence.jsonl");
        emit_evidence(path.to_str().expect("utf-8 temp path"), &[]);
        assert!(path.exists(), "evidence file must be created");
    }
}

#[cfg(test)]
mod resolve_bless_flag_tests {
    use super::resolve_bless_flag;

    #[test]
    fn neither_set_is_false() {
        assert!(!resolve_bless_flag(None, None));
    }

    #[test]
    fn bless_only_is_true() {
        assert!(resolve_bless_flag(None, Some("1")));
    }

    #[test]
    fn ci_only_is_false() {
        assert!(!resolve_bless_flag(Some("true"), None));
    }

    #[test]
    fn empty_strings_still_count_as_set() {
        // Both env vars are checked with `.is_some()`, not `.is_ok_and(!="")`:
        // an empty value still means "the operator asked for it".
        assert!(!resolve_bless_flag(Some(""), None));
        assert!(resolve_bless_flag(None, Some("")));
    }

    #[test]
    #[should_panic(expected = "refusing to bless")]
    fn ci_and_bless_together_panics() {
        // The gate itself — must fail loudly so a misconfigured CI job is
        // diagnosed at the point of misconfiguration, not as an
        // unexplained "snapshots didn't update".
        let _ = resolve_bless_flag(Some("true"), Some("1"));
    }
}

#[cfg(test)]
mod resolve_no_skip_flag_tests {
    use super::resolve_no_skip_flag;

    #[test]
    fn unset_is_false() {
        assert!(!resolve_no_skip_flag(None));
    }

    #[test]
    fn set_to_1_is_true() {
        assert!(resolve_no_skip_flag(Some("1")));
    }

    #[test]
    fn set_to_any_value_is_true() {
        // Same rule as the CI check for bless: presence, not value.
        assert!(resolve_no_skip_flag(Some("true")));
        assert!(resolve_no_skip_flag(Some("0")));
        assert!(resolve_no_skip_flag(Some("")));
    }
}

#[cfg(test)]
mod resolve_fixture_slice_tests {
    use super::resolve_fixture_slice;

    #[test]
    fn unset_is_no_slice() {
        assert!(
            resolve_fixture_slice(None)
                .expect("unset manifest")
                .is_none()
        );
    }

    #[test]
    fn reads_paths_and_ignores_comments_and_blanks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("fixtures.txt");
        std::fs::write(
            &path,
            "# slice\n\ncrates/glyim-test/tests/run-pass/a.g\n  crates/glyim-test/tests/compile-pass/b.g  \n",
        )
        .expect("write manifest");
        let slice = resolve_fixture_slice(path.to_str())
            .expect("slice")
            .expect("manifest path set");
        assert_eq!(slice.len(), 2);
        assert!(slice.contains("crates/glyim-test/tests/run-pass/a.g"));
        assert!(slice.contains("crates/glyim-test/tests/compile-pass/b.g"));
    }

    #[test]
    fn empty_manifest_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("fixtures.txt");
        std::fs::write(&path, "# only a comment\n").expect("write manifest");
        let err = resolve_fixture_slice(path.to_str()).expect_err("empty manifest must fail");
        assert!(
            err.to_string().contains("manifest lists no fixtures"),
            "{err}"
        );
    }

    #[test]
    fn missing_manifest_errors() {
        let err = resolve_fixture_slice(Some("/nonexistent-glyim-fixture-slice.txt"))
            .expect_err("missing manifest must fail");
        assert!(err.to_string().contains("cannot read manifest"), "{err}");
    }
}
