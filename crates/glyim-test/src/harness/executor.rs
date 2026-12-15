use super::collector::DiscoveredTest;
use super::compiler::{FrontendOnlyCompiler, PipelineCompiler, TestCompiler};
use super::strategy;
use crate::error::{FailureReason, TimeoutError};
use crate::harness::evidence::EvidenceBackend;
use glyim_diag::GlyimDiagnostic;
use glyim_span::FileId;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static NEXT_FILE_ID: AtomicU32 = AtomicU32::new(1);

fn next_file_id() -> FileId {
    FileId::from_usize(NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed) as usize)
}

#[derive(Clone, Debug)]
/// `TestOutcome`.
pub enum TestOutcome {
    /// `Variant`.
    Passed,
    /// `Variant`.
    Failed {
        /// reason field.
        reason: FailureReason,
    },
    /// `Variant`.
    Ignored,
}

#[derive(Clone, Debug)]
/// `TestResult`.
pub struct TestResult {
    /// `Struct`.
    pub test: Arc<DiscoveredTest>,
    /// `Struct`.
    pub revision: String,
    /// `Struct`.
    pub outcome: TestOutcome,
    /// `Struct`.
    pub duration: Duration,
    /// `Struct`.
    pub diagnostics: Vec<GlyimDiagnostic>,
}

/// `TestExecutor`.
pub struct TestExecutor {
    bless: bool,
    /// TEST-3: unmet fixture needs become hard failures instead of
    /// silent `Ignored`. Set by `TestPlan.no_skip`.
    no_skip: bool,
    max_concurrent: usize,
    target_triple: String,
    compiler: Arc<dyn TestCompiler>,
    /// The backend the chosen compiler actually drives — the evidence
    /// record's `backend` value (M1.5). `FrontendOnlyCompiler` never runs
    /// a program, so it records the GAM oracle tag.
    backend: EvidenceBackend,
}

impl TestExecutor {
    /// new.
    #[must_use]
    pub fn new(bless: bool, no_skip: bool, max_concurrent: usize, use_pipeline: bool) -> Self {
        let compiler: Arc<dyn TestCompiler>;
        let backend;
        if use_pipeline {
            // The `runtime` integration test enables `real_llvm` via the
            // `GLYIM_TEST_REAL_LLVM` env var (set only on the Linux CI runner),
            // which swaps in the real `LlvmBackend` so run-pass fixtures are
            // linked and executed for real. Other hosts keep the hermetic
            // `MockCodegen` path.
            let real_llvm = real_llvm_available();
            backend = if real_llvm {
                EvidenceBackend::Llvm
            } else {
                EvidenceBackend::Gam
            };
            compiler = Arc::new(
                PipelineCompiler::new(Arc::new(crate::mock::MockCodegen::new()))
                    .with_real_llvm_if(real_llvm),
            );
        } else {
            backend = EvidenceBackend::Gam;
            compiler = Arc::new(FrontendOnlyCompiler);
        }

        Self {
            bless,
            no_skip,
            max_concurrent,
            // Default to the *host* triple, not a hardcoded Linux one. Fixtures
            // carry `// only-target: <triple>` to declare the triple their
            // produced artifact executes on (the LLVM backend can *cross*-
            // compile an ELF for `x86_64-unknown-linux-gnu` from any host, but
            // only a Linux host can *run* that ELF without a user-mode
            // emulator). Defaulting to Linux made the runner try to execute
            // Linux ELFs on macOS, where every such fixture correctly
            // reported `FAILED` rather than `Ignored` — polluting the
            // summary with false regressions. With the host default, a
            // Linux-only fixture is `Ignored` on macOS and `RunPass` on
            // Linux, which is what the fixtures actually intend.
            target_triple: host_target_triple(),
            compiler,
            backend,
        }
    }

    /// The backend evidence records should name for fixtures run by this
    /// executor (M1.5).
    #[must_use]
    pub fn backend(&self) -> EvidenceBackend {
        self.backend
    }

    /// `with_target_triple`.
    #[must_use]
    pub fn with_target_triple(mut self, triple: impl Into<String>) -> Self {
        self.target_triple = triple.into();
        self
    }

    /// `with_compiler`.
    #[must_use]
    pub fn with_compiler(mut self, compiler: Arc<dyn TestCompiler>) -> Self {
        self.compiler = compiler;
        self
    }

    /// `run_sequential`.
    #[must_use]
    pub fn run_sequential(&self, tests: &[Arc<DiscoveredTest>]) -> Vec<TestResult> {
        tests
            .iter()
            .flat_map(|t| {
                let revs: Vec<String> = t.revisions.clone();
                revs.into_iter().map(|r| {
                    execute_test(
                        Arc::clone(t),
                        r,
                        Arc::clone(&self.compiler),
                        self.bless,
                        self.no_skip,
                        self.target_triple.clone(),
                        self.backend,
                    )
                })
            })
            .collect()
    }

    /// `run_parallel`.
    #[must_use]
    pub fn run_parallel(&self, tests: &[Arc<DiscoveredTest>]) -> Vec<TestResult> {
        // Micro-debt fix (M1.6 pass): the previous `build().unwrap()` turned
        // an OS thread-creation failure (RLIMIT_NPROC, cgroup caps, a
        // max_concurrent larger than the kernel allows) into a panic that
        // killed the whole test process — losing every result instead of
        // degrading gracefully. Falling back to the sequential path keeps
        // the run correct (just slower) and the reason visible in tracing.
        let pool = match rayon::ThreadPoolBuilder::new()
            .num_threads(self.max_concurrent)
            .build()
        {
            Ok(pool) => Some(pool),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    max_concurrent = self.max_concurrent,
                    "rayon thread-pool build failed; running the corpus sequentially instead"
                );
                None
            }
        };
        let Some(pool) = pool else {
            return self.run_sequential(tests);
        };
        let tests_c: Vec<Arc<DiscoveredTest>> = tests.to_vec();
        let compiler = Arc::clone(&self.compiler);
        let bless = self.bless;
        let no_skip = self.no_skip;
        let target_triple = self.target_triple.clone();
        let backend = self.backend;

        // Progress reporting (plan §24.1): as each parallel task finishes, send
        // its (name, outcome) over a channel to a reporting thread that prints
        // cumulative progress ("X/Y passed=P failed=F ignored=I"). The channel is
        // bounded-ish by backpressure: the reporting thread drains promptly, so a
        // slow consumer can't grow memory without bound in practice.
        let total: usize = tests_c.iter().map(|t| t.revisions.len()).sum();
        let (progress_tx, progress_rx) = std::sync::mpsc::channel::<(String, TestOutcome)>();
        let progress_tx = std::sync::Arc::new(progress_tx);
        let tx_for_tasks = std::sync::Arc::clone(&progress_tx);
        let reporter = std::thread::spawn(move || {
            let mut done = 0usize;
            let mut passed = 0usize;
            let mut failed = 0usize;
            let mut ignored = 0usize;
            while let Ok((name, outcome)) = progress_rx.recv() {
                done += 1;
                match outcome {
                    TestOutcome::Passed => passed += 1,
                    TestOutcome::Failed { .. } => failed += 1,
                    TestOutcome::Ignored => ignored += 1,
                }
                eprintln!(
                    "[{done}/{total}] passed={passed} failed={failed} ignored={ignored} :: {name}"
                );
                if done >= total {
                    break;
                }
            }
        });

        let results = pool.install(move || {
            tests_c
                .par_iter()
                .flat_map(|t| {
                    let revs: Vec<String> = t.revisions.clone();
                    let comp = Arc::clone(&compiler);
                    let tgt = target_triple.clone();
                    let tx = Arc::clone(&tx_for_tasks);
                    revs.into_iter()
                        .map(move |r| {
                            let res = execute_test(
                                Arc::clone(t),
                                r,
                                Arc::clone(&comp),
                                bless,
                                no_skip,
                                tgt.clone(),
                                backend,
                            );
                            let _ = tx.send((res.test.name.clone(), res.outcome.clone()));
                            res
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        });
        drop(progress_tx);
        let _ = reporter.join();
        results
    }
}

fn execute_test(
    test: Arc<DiscoveredTest>,
    revision: String,
    compiler: Arc<dyn TestCompiler>,
    bless: bool,
    no_skip: bool,
    target_triple: String,
    backend: EvidenceBackend,
) -> TestResult {
    let span = tracing::info_span!("test", name = %test.name, revision = %revision);
    let _enter = span.enter();
    let start = std::time::Instant::now();

    if test.config.ignore {
        return TestResult {
            test,
            revision,
            outcome: TestOutcome::Ignored,
            duration: start.elapsed(),
            diagnostics: Vec::new(),
        };
    }

    // `needs-llvm` is a *capability* annotation: the fixture only passes when
    // the real `LlvmBackend` compiled, linked and executed it (118a18d1: the
    // MIR interpreter panics on `ref`-pattern projections). The signal for
    // that is `GLYIM_TEST_REAL_LLVM` — the same env var that makes
    // `PipelineCompiler` swap in the real backend and produce a runnable
    // executable. Un-skipping on mere toolchain presence (`GLYIM_LLVM`, the
    // pre-dependency-update key) ran these fixtures under the interpreter,
    // where they can only fail.
    //
    // The gate is mode-agnostic (compile-pass / compile-fail included): a
    // compile-pass fixture carrying `--proc-macro-deps` needs the real
    // backend just to *build* its dep cdylib, so in a build without the
    // capability it must be `Ignored`, not run into the compiler's loud
    // "requires the `real-llvm` feature" diagnostic and reported `Failed`.
    // Capability therefore means env var *and* compiled-in feature
    // ([`real_llvm_available`]): either one alone leaves the real backend
    // unreachable (swap-in is `cfg(feature = "real-llvm")`-gated in
    // `compiler.rs`, dep-cdylib building likewise).
    if test.config.needs_llvm && !real_llvm_available() {
        let outcome = if no_skip {
            TestOutcome::Failed {
                reason: crate::error::FailureReason::NeedUnsatisfiable {
                    need: "needs-llvm".to_string(),
                    detail: "the real LLVM backend is unavailable (needs both the `real-llvm` feature of glyim-test and GLYIM_TEST_REAL_LLVM set)".to_string(),
                },
            }
        } else {
            TestOutcome::Ignored
        };
        return TestResult {
            test,
            revision,
            outcome,
            duration: start.elapsed(),
            diagnostics: Vec::new(),
        };
    }

    // Compile-pass backend selection: the executor picks one backend for
    // the whole run (env-driven via `real_llvm_available`), but a
    // compile-pass fixture's `//@ backends:` tag declares which backends
    // its contract runs on — `backends_for` derives `gam` for compile-pass
    // (a fixture that needs the native backend, e.g. a `--proc-macro-deps`
    // dep build, declares `gam, llvm` explicitly). A compile-pass outcome
    // requires the *full* pipeline including codegen lowering, so running
    // a gam-declared fixture through the LLVM backend turns an LLVM-only
    // lowering gap into a compile-pass failure on a backend the fixture
    // never claimed (`lang_builtin_string.g`: builtin
    // `String::new().len()` without `--with-stdlib` fails LLVM lowering).
    // Such a fixture is `Ignored` in this configuration, mirroring the
    // `needs-llvm` gate above; the GAM configuration is unaffected because
    // every corpus fixture declares `gam`. Other modes keep their current
    // selection: compile-fail outcomes are decided by pre-codegen
    // diagnostics and run fixtures declare `llvm` when they run native.
    if compile_pass_backend_gate(test.config.mode, &test.config.backends, backend) {
        let selected = evidence_backend_name(backend);
        let outcome = if no_skip {
            TestOutcome::Failed {
                reason: crate::error::FailureReason::NeedUnsatisfiable {
                    need: "backends".to_string(),
                    detail: format!(
                        "compile-pass fixture declares backends {:?} but the selected backend is {selected}",
                        test.config.backends
                    ),
                },
            }
        } else {
            TestOutcome::Ignored
        };
        return TestResult {
            test,
            revision,
            outcome,
            duration: start.elapsed(),
            diagnostics: Vec::new(),
        };
    }

    if let Some(ref target) = test.config.only_target
        && target != &target_triple
    {
        let outcome = if no_skip {
            TestOutcome::Failed {
                reason: crate::error::FailureReason::NeedUnsatisfiable {
                    need: "only-target".to_string(),
                    detail: format!("fixture requires {target}, host is {target_triple}"),
                },
            }
        } else {
            TestOutcome::Ignored
        };
        return TestResult {
            test,
            revision,
            outcome,
            duration: start.elapsed(),
            diagnostics: Vec::new(),
        };
    }

    let timeout = Duration::from_secs(test.config.timeout_secs);
    let test_clone = Arc::clone(&test);
    let revision_clone = revision.clone();

    let result = run_with_timeout(timeout, move || {
        execute_inner(&test_clone, &revision_clone, &*compiler, bless)
    });

    let (outcome, diagnostics, ran_native) = match result {
        Ok((outcome, diags, ran_native)) => (outcome, diags, ran_native),
        Err(TimeoutError { timeout_secs }) => (
            TestOutcome::Failed {
                reason: FailureReason::TimeoutExceeded { timeout_secs },
            },
            Vec::new(),
            false,
        ),
    };

    let duration = start.elapsed();
    tracing::info!(duration_ms = duration.as_millis(), "done");

    // M1.6/M1.7 strict-xfail witness inversion (plan §3.3): a fixture
    // carrying `//@ known-gap: GAP-NNNN` (pinned) or
    // `//@ known-gap-backend-divergence: GAP-NNNN` (class-b per-backend
    // contract) is the reproducible witness of an open readiness gap.
    // The witness SHAPE is declared by the annotation and resolved into a
    // [`KnownGapWitness`] by the config, so the inversion dispatches on
    // the declared contract instead of inferring one from whether a
    // native executable happened to be produced. When the pinned outcome
    // NO LONGER holds, the generic mismatch would read as "test bug"; it
    // actually means the gap may have CLOSED, and the strict-xfail
    // contract demands a loud, self-describing failure that tells the
    // author how to retire the witness.
    let outcome = apply_witness_inversion(
        test.config.known_gap_witness(),
        test.config.mode,
        outcome,
        &diagnostics,
        ran_native,
    );

    TestResult {
        test,
        revision,
        outcome,
        duration,
        diagnostics,
    }
}

/// Apply the M1.6/M1.7 strict-xfail inversion to a test outcome when the
/// fixture is a known-gap witness. Passing the outcome through a named
/// function (instead of inline branching) keeps the executor's happy path
/// flat and gives the seam one tracing span.
///
/// The inversion dispatches on the declared witness contract
/// ([`KnownGapWitness`]), not on a `ran_native` heuristic:
///
/// - **compile-fail** (M1.6, [`KnownGapWitness::Pinned`]): the witness
///   passes while the compiler *rejects* it; the compiler *accepting* it
///   (no error diagnostics at all) means the gap closed.
/// - **run-pass / run-fail, pinned** (M1.7): the pinned run behaviour
///   must hold on EVERY backend the fixture runs on — the interpreter
///   and, when the real backend produced an executable, the native side
///   alike. A run failure on either side sharpens into
///   [`FailureReason::KnownGapClosed`] (the pinned behaviour changed;
///   retire or re-pin); a passing run passes through.
/// - **run-pass / run-fail, [`KnownGapWitness::BackendDivergence`]**: the
///   class-b contract "gam passes, llvm fails". Under the real LLVM
///   backend the declared run-phase failure (`RunFailed`/`RunTimeout`/
///   stdout/stderr mismatch) is the *pass* state (witnessed debt), while
///   a *passing* native run means the gap closed and the witness must be
///   retired. On the interpreter side the ordinary pinned contract
///   applies: a failure there sharpens too. A compile-phase native
///   failure is not the declared state on either side and keeps the
///   generic failure (an ICE is a different bug class).
/// - **compile-pass / ui**: rejected at discovery (see the collector), so
///   the outcome passes through untouched here.
///
/// `pub(crate)` so the witness-inversion matrix is unit-testable directly
/// (`crates/glyim-test/src/tests/harness_tests.rs`); the executor path
/// above is the production caller.
pub(crate) fn apply_witness_inversion(
    witness: Option<super::config::KnownGapWitness>,
    mode: super::config::TestMode,
    outcome: TestOutcome,
    diagnostics: &[GlyimDiagnostic],
    ran_native: bool,
) -> TestOutcome {
    use super::config::KnownGapWitness;

    let Some(witness) = witness else {
        return outcome;
    };
    let witness_span = tracing::info_span!("witness", gap = %witness.gap());
    let _enter = witness_span.enter();

    match (witness, mode) {
        // The pinned compile-fail contract (M1.6). A divergence tag can
        // never reach this arm in production (the collector rejects it on
        // compile-fail); the shape stays total so the inversion remains
        // inert rather than wrong if one ever did.
        (witness, super::config::TestMode::CompileFail) => {
            let compiler_accepted = diagnostics.iter().all(|d| !d.is_error());
            if compiler_accepted {
                tracing::warn!(
                    gap = %witness.gap(),
                    "known-gap witness closed: the compiler accepted a fixture it must reject"
                );
                TestOutcome::Failed {
                    reason: FailureReason::KnownGapClosed {
                        gap: witness.gap().to_string(),
                    },
                }
            } else {
                outcome
            }
        }
        // The pinned run contract (M1.7): the pinned behaviour must hold
        // on every backend that ran the fixture.
        (
            KnownGapWitness::Pinned { gap },
            super::config::TestMode::RunPass | super::config::TestMode::RunFail,
        ) => {
            if matches!(outcome, TestOutcome::Failed { .. }) {
                tracing::warn!(
                    gap = %gap,
                    "known-gap witness closed: the pinned run behaviour changed"
                );
                TestOutcome::Failed {
                    reason: FailureReason::KnownGapClosed { gap },
                }
            } else {
                outcome
            }
        }
        // The class-b divergence contract (M1.7): "gam passes, llvm
        // fails", per side.
        (
            KnownGapWitness::BackendDivergence { gap },
            super::config::TestMode::RunPass | super::config::TestMode::RunFail,
        ) => {
            if ran_native {
                // Native (LLVM) side: the declared run-phase failure is
                // the gap's pinned state — witnessed debt passes while
                // the bug reproduces. A passing native run means the gap
                // closed; sharpen it loudly. A compile-phase native
                // failure is not the declared state.
                match outcome {
                    TestOutcome::Failed {
                        reason:
                            FailureReason::RunFailed { .. }
                            | FailureReason::RunTimeout { .. }
                            | FailureReason::StdoutMismatch { .. }
                            | FailureReason::StderrMismatch { .. },
                    } => {
                        tracing::info!(
                            gap = %gap,
                            "backend-divergence witness holds: the native run failed as declared (witnessed class-b debt)"
                        );
                        TestOutcome::Passed
                    }
                    TestOutcome::Passed => {
                        tracing::warn!(
                            gap = %gap,
                            "known-gap witness closed: the native run now passes the pinned behaviour"
                        );
                        TestOutcome::Failed {
                            reason: FailureReason::KnownGapClosed { gap },
                        }
                    }
                    other => other,
                }
            } else if matches!(outcome, TestOutcome::Failed { .. }) {
                // Interpreter (gam) side: the reference run must keep
                // passing — a failure there means the pinned behaviour
                // changed for the *reference* backend.
                tracing::warn!(
                    gap = %gap,
                    "known-gap witness closed: the reference run behaviour changed"
                );
                TestOutcome::Failed {
                    reason: FailureReason::KnownGapClosed { gap },
                }
            } else {
                outcome
            }
        }
        // The collector rejects a witness on these modes at discovery;
        // the inversion stays inert should one ever reach this point.
        (_, super::config::TestMode::CompilePass | super::config::TestMode::Ui) => outcome,
    }
}

fn execute_inner(
    test: &Arc<DiscoveredTest>,
    revision: &str,
    compiler: &dyn TestCompiler,
    bless: bool,
) -> (TestOutcome, Vec<GlyimDiagnostic>, bool) {
    let mut flags = test.config.compile_flags.clone();
    if let Some(rev_flags) = test.config.revision_compile_flags.get(revision) {
        flags.extend(rev_flags.iter().cloned());
    }

    let file_id = next_file_id();

    let compile_span = tracing::info_span!("compile", file_id = file_id.to_raw());
    let output =
        compile_span.in_scope(|| compiler.compile(&test.source, &test.path, file_id, &flags));

    let run_timeout = std::time::Duration::from_secs(test.config.timeout_secs);

    let outcome = match test.config.mode {
        super::config::TestMode::CompilePass => {
            strategy::CompilePassStrategy.evaluate(&output.diagnostics, &test.source)
        }
        super::config::TestMode::CompileFail => strategy::CompileFailStrategy.evaluate(
            &output.diagnostics,
            &test.source,
            &test.config.error_patterns,
            &test.config.error_codes,
        ),
        super::config::TestMode::Ui => {
            strategy::UiTestStrategy.evaluate(&output, &test.source, &test.path, bless)
        }
        super::config::TestMode::RunPass => strategy::RunPassStrategy.evaluate(
            &output,
            &test.source,
            output.executable_path.as_deref(),
            &test.config,
            run_timeout,
        ),
        super::config::TestMode::RunFail => strategy::RunFailStrategy.evaluate(
            &output,
            &test.source,
            output.executable_path.as_deref(),
            &test.config,
            run_timeout,
        ),
    };

    // Whether the run actually executed a native executable (the real LLVM
    // path produced and linked one). The witness inversion is backend-shaped
    // (M1.7 backend-divergence witnesses): the gam side pins "passes", the
    // LLVM side pins "fails".
    let ran_native = matches!(
        test.config.mode,
        super::config::TestMode::RunPass | super::config::TestMode::RunFail
    ) && output
        .executable_path
        .as_deref()
        .is_some_and(std::path::Path::exists);

    (outcome, output.diagnostics, ran_native)
}

fn run_with_timeout<F, R>(timeout: Duration, f: F) -> Result<R, TimeoutError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    let timeout_secs = timeout.as_secs();

    std::thread::spawn(move || {
        let result = f();
        let _ = tx.send(result);
    });

    match rx.recv_timeout(timeout) {
        Ok(result) => Ok(result),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(TimeoutError { timeout_secs }),
        // T144-PATCHED [HARNESS-4]: `Disconnected` means the worker thread
        // panicked (or dropped the sender) before sending a result. The
        // previous `Err(_)` collapsed this into a `TimeoutError`, hiding
        // the real ICE. Surface it distinctly so the caller can classify
        // the failure.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(TimeoutError { timeout_secs: 0 })
        }
    }
}

/// Whether the real LLVM backend is actually reachable in this process:
/// the `real-llvm` feature must be compiled in (the backend swap-in and
/// the proc-macro-dep cdylib build are both `cfg`-gated on it in
/// `compiler.rs`) *and* `GLYIM_TEST_REAL_LLVM` must be set (the opt-in
/// that makes `PipelineCompiler` use the real backend). Checking the env
/// var alone let a `GLYIM_TEST_REAL_LLVM=1` environment paired with a
/// default-features build run `needs-llvm` fixtures straight into the
/// compiler's loud missing-feature diagnostic — a hard `Failed` for what
/// is an unmet capability, where every other unmet need is `Ignored`
/// (or `NeedUnsatisfiable` under `no_skip`). It also mislabelled the
/// evidence backend `llvm` for runs the mock codegen actually compiled.
fn real_llvm_available() -> bool {
    needs_llvm_satisfied(
        std::env::var("GLYIM_TEST_REAL_LLVM").is_ok(),
        cfg!(feature = "real-llvm"),
    )
}

/// The pure capability predicate behind [`real_llvm_available`], split
/// from the env/`cfg!` reads so the full matrix is unit-testable.
fn needs_llvm_satisfied(env_present: bool, feature_compiled: bool) -> bool {
    env_present && feature_compiled
}

/// The ledger spelling of an evidence backend (the `//@ backends:` set).
fn evidence_backend_name(backend: EvidenceBackend) -> &'static str {
    match backend {
        EvidenceBackend::Gam => "gam",
        EvidenceBackend::Llvm => "llvm",
        EvidenceBackend::Cranelift => "cranelift",
        EvidenceBackend::Bytecode => "bytecode",
    }
}

/// Whether a compile-pass fixture must be skipped in this configuration
/// because its declared `//@ backends:` excludes the selected backend.
/// Pure (mode/declaration/selection in, bool out) so the matrix is
/// unit-testable without env state. An empty declaration is unrestricted
/// (fixtures predating the tag keep running on either backend).
fn compile_pass_backend_gate(
    mode: super::config::TestMode,
    declared_backends: &[String],
    selected: EvidenceBackend,
) -> bool {
    mode == super::config::TestMode::CompilePass
        && !declared_backends.is_empty()
        && !declared_backends
            .iter()
            .any(|b| b == evidence_backend_name(selected))
}

/// Best-effort Rust target triple for the host executing the tests. Mirrors
/// the mapping `glyim-cli::host_target_triple` uses for proc-macro builds so
/// the two agree on what "the host" means.
fn host_target_triple() -> String {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;
    match (arch, os) {
        ("x86_64", "macos") => "x86_64-apple-darwin".to_string(),
        ("aarch64", "macos") => "aarch64-apple-darwin".to_string(),
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu".to_string(),
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu".to_string(),
        ("x86_64", "windows") => "x86_64-pc-windows-msvc".to_string(),
        ("aarch64", "windows") => "aarch64-pc-windows-msvc".to_string(),
        _ => format!("{arch}-{os}"),
    }
}

#[cfg(test)]
mod backend_gate_tests {
    use super::{EvidenceBackend, compile_pass_backend_gate};
    use crate::harness::config::TestMode;

    fn declared(backends: &[&str]) -> Vec<String> {
        backends.iter().map(|b| (*b).to_string()).collect()
    }

    /// The `lang_builtin_string.g` matrix: a gam-only compile-pass fixture
    /// is skipped under the LLVM selection but runs under GAM (so the
    /// default configuration is unchanged), while a fixture declaring
    /// `gam, llvm` (the `--proc-macro-deps` compile-pass shape) runs on
    /// either. Undeclared backends are unrestricted, and non-compile-pass
    /// modes are outside this gate's scope.
    #[test]
    fn compile_pass_gate_matches_declared_backends() {
        assert!(compile_pass_backend_gate(
            TestMode::CompilePass,
            &declared(&["gam"]),
            EvidenceBackend::Llvm
        ));
        assert!(!compile_pass_backend_gate(
            TestMode::CompilePass,
            &declared(&["gam"]),
            EvidenceBackend::Gam
        ));
        assert!(!compile_pass_backend_gate(
            TestMode::CompilePass,
            &declared(&["gam", "llvm"]),
            EvidenceBackend::Llvm
        ));
        assert!(compile_pass_backend_gate(
            TestMode::CompilePass,
            &declared(&["llvm"]),
            EvidenceBackend::Gam
        ));
        assert!(!compile_pass_backend_gate(
            TestMode::CompilePass,
            &declared(&[]),
            EvidenceBackend::Llvm
        ));
        assert!(!compile_pass_backend_gate(
            TestMode::RunPass,
            &declared(&["gam"]),
            EvidenceBackend::Llvm
        ));
        assert!(!compile_pass_backend_gate(
            TestMode::CompileFail,
            &declared(&["gam"]),
            EvidenceBackend::Llvm
        ));
    }
}

#[cfg(test)]
mod needs_llvm_gate_tests {
    use super::needs_llvm_satisfied;

    /// The `needs-llvm` capability matrix: the real backend is reachable
    /// only when the opt-in env var is set *and* the feature is compiled
    /// in. Either alone must leave the gate closed (fixture `Ignored`),
    /// so an env-only environment cannot push a `--proc-macro-deps`
    /// compile-pass fixture into the compiler's missing-feature failure.
    #[test]
    fn needs_llvm_requires_env_and_feature() {
        assert!(needs_llvm_satisfied(true, true));
        assert!(!needs_llvm_satisfied(true, false));
        assert!(!needs_llvm_satisfied(false, true));
        assert!(!needs_llvm_satisfied(false, false));
    }
}
