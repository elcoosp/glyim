//! Performance/measurement readiness-gate evidence (`perf/measurements.json`,
//! schema `glyim.bench-measurements/1`).
//!
//! The plan's performance gates (RG-04 determinism, RG-11 compile-time
//! budgets, RG-12 scaling, RG-13 memory, RG-16 IDE latency, RG-17
//! reproducible release) are the only release gates whose evidence is a
//! *measurement run* rather than a registry count. This module is the
//! committed document those runs write and the ledger gate engine reads:
//!
//! - [`Measurements`] is the strict (`deny_unknown_fields`) document; every
//!   section is optional so a host that can only measure some dimensions
//!   records exactly what it measured and leaves the rest honestly absent
//!   (the gate engine renders an absent section as `unmeasured`, never as a
//!   silent pass).
//! - [`load_measurements`] reads `ROOT/perf/measurements.json`; a missing
//!   file is `Ok(None)` (no gate has a measurement yet), a malformed or
//!   foreign-schema file is an error so a typo cannot silently turn a gate
//!   `unmeasured`.
//! - [`Measurements::to_json_pretty`] renders the deterministic document the
//!   producer (`glyim-bench measure`) writes.
//!
//! No verdicts live here (plan C1): the document records what was measured
//! (thread counts, seeds, p95s, exponents, RSS, digests) and the ledger's
//! rule arms compare those numbers against the plan's thresholds on every
//! `ledger gates` run.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::budget::BudgetFile;
use crate::corpus::{CorpusFamily, generate};
use crate::error::BenchError;
use crate::report::BenchReport;
use crate::scaling::{ScalingSample, fit_scaling};

/// Schema tag pinned for the measurements document.
pub const MEASUREMENTS_SCHEMA: &str = "glyim.bench-measurements/1";

/// Counter-source label recorded when RG-11 instruction counts are the
/// emitted LLVM IR's instruction total. LLVM IR is a deterministic,
/// host-independent function of the source, so these counts are the same on
/// every host (unlike `perf stat` / `callgrind`, which also need to be
/// installed) and can be budgeted against.
pub const COMPILE_TIME_LLVM_IR_SOURCE: &str = "llvm-ir";

/// Repo-relative path of the committed measurements document.
pub const MEASUREMENTS_PATH: &str = "perf/measurements.json";

/// Fixtures the determinism and reproducibility procedures compile.
pub const MEASURE_FIXTURES: [&str; 2] = ["wide-0-32", "deep-0-32"];

/// Thread counts (`--codegen-units`) the determinism matrix covers.
pub const MEASURE_THREADS: [u64; 5] = [1, 2, 4, 8, 16];

/// `GLYIM_CHAOS` hash seeds the determinism matrix covers (`0` is the
/// zero-key default).
pub const MEASURE_SEEDS: [u64; 3] = [0, 1, 42];

/// Input sizes the scaling fits measure.
pub const MEASURE_SCALING_SIZES: [usize; 4] = [16, 32, 64, 128];

/// Repo-relative directory holding the RG-15 runtime benchmark set: one
/// `<name>.g` Glyim program plus a C reference implementation `<name>.c`.
pub const RUNTIME_BENCH_DIR: &str = "tools/glyim-bench/runtime-bench";

/// The RG-15 runtime benchmark set (each program has a C `-O2` reference).
pub const RUNTIME_BENCH_PROGRAMS: [&str; 10] = [
    "closure-call",
    "collatz",
    "fib-iter",
    "fib-rec",
    "gcd",
    "match-dispatch",
    "prime-count",
    "sum-mod",
    "trait-dispatch",
    "tree-walk",
];

/// The reference implementation the RG-15 runtime measurements compare
/// against.
pub const RUNTIME_REFERENCE: &str = "cc -O2";

/// Corpus programs the memory procedure measures (all budgeted families ×
/// seeds; `macro` is excluded because its `--with-stdlib` CLI path is a
/// tracked gap — see `perf/BASELINE.md`).
pub const MEASURE_MEMORY_PROGRAMS: [&str; 12] = [
    "wide-0-32",
    "wide-1-32",
    "deep-0-32",
    "deep-1-32",
    "generic-0-32",
    "generic-1-32",
    "trait-0-32",
    "trait-1-32",
    "match-0-32",
    "match-1-32",
    "closure-0-32",
    "closure-1-32",
];

/// Measurement document shape; every section is optional (an absent section
/// is the honest "not measured on this host" state).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurements {
    /// Schema tag, always [`MEASUREMENTS_SCHEMA`].
    pub schema: String,
    /// RG-04: outputs compiled under the determinism matrix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub determinism: Option<DeterminismEvidence>,
    /// RG-11: compile-time instruction counts against budgets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_time: Option<CompileTimeEvidence>,
    /// RG-12: fitted scaling exponents per generator family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling: Option<ScalingEvidence>,
    /// RG-13: peak child RSS per corpus program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryEvidence>,
    /// RG-15: generated-code runtime against reference implementations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeEvidence>,
    /// RG-16: LSP p95 latencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ide_latency: Option<IdeLatencyEvidence>,
    /// RG-17: bit-identical artifacts from independent builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reproducibility: Option<ReproducibilityEvidence>,
}

impl Measurements {
    /// An empty document (no section measured yet).
    #[must_use]
    pub fn empty() -> Self {
        Self {
            schema: MEASUREMENTS_SCHEMA.to_string(),
            determinism: None,
            compile_time: None,
            scaling: None,
            memory: None,
            runtime: None,
            ide_latency: None,
            reproducibility: None,
        }
    }

    /// Pretty-printed JSON (deterministic field order via the struct shape).
    ///
    /// # Errors
    ///
    /// [`crate::error::BenchError::ReportParse`] if serialisation fails
    /// (cannot happen for in-memory values; kept for the `Result`-shaped
    /// seam every writer in this crate shares).
    pub fn to_json_pretty(&self) -> Result<String, crate::error::BenchError> {
        serde_json::to_string_pretty(self)
            .map(|mut text| {
                text.push('\n');
                text
            })
            .map_err(|err| crate::error::BenchError::ReportParse {
                detail: err.to_string(),
            })
    }
}

/// RG-04 determinism matrix evidence: compiled outputs under the threads ×
/// hash seeds × path prefixes × machines matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeterminismEvidence {
    /// Thread counts the output was produced under (`--codegen-units`).
    pub threads: Vec<u64>,
    /// `GLYIM_CHAOS` hash seeds (`0` = default zero-key seed).
    pub seeds: Vec<u64>,
    /// Distinct source path prefixes the program was compiled from.
    pub path_prefixes: Vec<String>,
    /// Machines the matrix ran on (the plan requires two).
    pub machines: Vec<String>,
    /// Distinct (program, configuration) compilations compared.
    pub cases: u64,
    /// True when every case produced byte-identical output.
    pub identical: bool,
    /// SHA-256 of the sorted per-case digests (hex).
    pub digest: String,
}

/// RG-11 compile-time budget evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileTimeEvidence {
    /// Counter source the counts came from: [`COMPILE_TIME_LLVM_IR_SOURCE`]
    /// (emitted LLVM IR instruction count), or `wall` when the IR could not
    /// be produced and no instruction count is available.
    pub source: String,
    /// One row per budgeted benchmark program.
    pub entries: Vec<CompileTimeEntry>,
}

/// One benchmark program's instruction count and budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileTimeEntry {
    /// Budget key (the report's `program`).
    pub program: String,
    /// Emitted LLVM IR instruction count (`source` names the counter), when
    /// the program compiled to IR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_mean: Option<u64>,
    /// Committed instruction budget (`max_instructions_mean`), when one is
    /// declared in `perf/budgets.toml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_instructions: Option<u64>,
}

/// RG-12 scaling evidence: one fitted exponent per generator family.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalingEvidence {
    /// One fit per generator family.
    pub entries: Vec<ScalingEntry>,
}

/// One generator family's fitted scaling exponent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalingEntry {
    /// Generator family (`wide`, `deep`, `generic`, `trait`, `match`,
    /// `macro`, `closure`).
    pub generator: String,
    /// Fitted log-log exponent over the measured sizes; `None` when the
    /// family could not be measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exponent: Option<f64>,
    /// Number of input sizes the fit consumed.
    pub points: u64,
}

/// RG-13 memory evidence: per-program child peak RSS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryEvidence {
    /// One row per measured corpus program.
    pub entries: Vec<MemoryEntry>,
}

/// One corpus program's peak RSS and optional committed budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryEntry {
    /// Measured program (the corpus program's name).
    pub program: String,
    /// Peak child RSS observed, in KiB.
    pub peak_rss_kb: u64,
    /// Committed RSS budget, in KiB; `None` while the budget is
    /// uncalibrated (`cal.` in the plan).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_rss_kb: Option<u64>,
}

/// RG-15 generated-code performance evidence: per-benchmark runtime of the
/// generated native binary (`glyim --emit=exec -O2`) against a compiled
/// reference implementation (`cc -O2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEvidence {
    /// Reference implementation the generated binaries were compared to.
    pub reference: String,
    /// Calibrated geo-mean budget for the per-benchmark `generated /
    /// reference` runtime ratio, when declared in `perf/budgets.toml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_geo_mean_ratio: Option<f64>,
    /// One row per runtime benchmark.
    pub entries: Vec<RuntimeEntry>,
}

/// One runtime benchmark's measured mean against its reference mean.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEntry {
    /// Benchmark program name (`<name>.g` / `<name>.c`).
    pub program: String,
    /// Mean runtime of the generated native binary, in nanoseconds.
    pub mean_ns: u64,
    /// Mean runtime of the reference implementation, in nanoseconds.
    pub reference_mean_ns: u64,
}

/// RG-16 IDE latency evidence: LSP p95 for a single-body edit (diagnostics)
/// and for completion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdeLatencyEvidence {
    /// Number of timed edits/requests the p95 was computed over.
    pub samples: u64,
    /// p95 time from a single-body edit to the published diagnostics, ms.
    pub diagnostics_p95_ms: f64,
    /// p95 completion request latency, ms.
    pub completion_p95_ms: f64,
}

/// RG-17 reproducible release evidence: the same artifact built
/// independently, twice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReproducibilityEvidence {
    /// Independent builds compared per artifact (the plan requires two).
    pub builds: u64,
    /// One row per artifact.
    pub artifacts: Vec<ReproducibilityArtifact>,
}

/// One artifact's per-build digests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReproducibilityArtifact {
    /// Artifact name (e.g. the corpus program stem).
    pub name: String,
    /// SHA-256 digests (hex), one per independent build.
    pub digests: Vec<String>,
}

/// Reads and validates `ROOT/perf/measurements.json`.
///
/// A missing file is `Ok(None)` — no measurement has been recorded yet, so
/// every measurement-backed gate is honestly `unmeasured`. A malformed or
/// foreign-schema file is `Err(message)` so the ledger reports it as an
/// error diagnostic instead of quietly degrading to `unmeasured`.
///
/// # Errors
///
/// Unreadable file (other than `NotFound`), invalid JSON, or a schema tag
/// other than [`MEASUREMENTS_SCHEMA`].
pub fn load_measurements(root: &Path) -> Result<Option<Measurements>, String> {
    let path = root.join(MEASUREMENTS_PATH);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let document: Measurements =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    if document.schema != MEASUREMENTS_SCHEMA {
        return Err(format!(
            "{}: schema tag is {:?}, expected {MEASUREMENTS_SCHEMA:?}",
            path.display(),
            document.schema
        ));
    }
    Ok(Some(document))
}

// -- measurement producers -------------------------------------------------

/// Inputs of the measurement suite (`glyim-bench measure`).
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureOptions {
    /// Compiler binary under measurement.
    pub glyim: PathBuf,
    /// Committed corpus directory (`tools/glyim-bench/corpus`).
    pub corpus: PathBuf,
    /// Machine label recorded in the determinism matrix (two labels across
    /// two hosts satisfy the plan's "two machines" dimension).
    pub machine: String,
    /// Optional LSP latency section (from the `glyim-lsp` latency probe).
    pub ide_latency: Option<IdeLatencyEvidence>,
    /// Committed budgets file (`perf/budgets.toml`).
    pub budgets: PathBuf,
    /// Committed RG-15 runtime benchmark directory.
    pub runtime_bench: PathBuf,
    /// Iterations per scaling point (at least one).
    pub iterations: usize,
}

fn io_error(path: &Path, err: std::io::Error) -> BenchError {
    BenchError::ReportWrite {
        path: path.display().to_string(),
        detail: err.to_string(),
    }
}

fn scratch_root(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("glyim-measure-{}-{tag}", std::process::id()))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn sha256_file(path: &Path) -> Result<String, BenchError> {
    let bytes = fs::read(path).map_err(|err| io_error(path, err))?;
    Ok(sha256_bytes(&bytes))
}

fn run_compiler(glyim: &Path, args: &[String], chaos_seed: Option<u64>) -> Result<(), BenchError> {
    let mut command = Command::new(glyim);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(seed) = chaos_seed {
        command.env("GLYIM_CHAOS", seed.to_string());
    }
    let status = command.status().map_err(|err| BenchError::CommandLaunch {
        program: glyim.display().to_string(),
        detail: err.to_string(),
    })?;
    if !status.success() {
        return Err(BenchError::ChildFailed {
            program: glyim.display().to_string(),
            code: status.code(),
        });
    }
    Ok(())
}

fn compile_object(
    glyim: &Path,
    source: &Path,
    out: &Path,
    codegen_units: u64,
    extra_flags: &[String],
    chaos_seed: Option<u64>,
) -> Result<(), BenchError> {
    let mut args = vec![
        source.display().to_string(),
        "--emit=obj".to_string(),
        "-o".to_string(),
        out.display().to_string(),
        "--codegen-units".to_string(),
        codegen_units.to_string(),
    ];
    args.extend(extra_flags.iter().cloned());
    run_compiler(glyim, &args, chaos_seed)
}

/// Measures the RG-04 determinism matrix: compiles each fixture under every
/// thread count × hash seed × path prefix and compares the object bytes.
///
/// # Errors
///
/// Any compiler launch/exit failure or filesystem error of the scratch
/// workspace.
pub fn measure_determinism(
    glyim: &Path,
    corpus: &Path,
    machine: &str,
) -> Result<DeterminismEvidence, BenchError> {
    let root = scratch_root("det");
    let prefixes = ["prefix-a", "prefix-b"];
    let mut unique = Vec::new();
    let mut cases = 0u64;
    let mut identical = true;
    for fixture in MEASURE_FIXTURES {
        let committed = corpus.join(format!("{fixture}.g"));
        let mut fixture_digests = Vec::new();
        for prefix in prefixes {
            let dir = root.join(prefix);
            fs::create_dir_all(&dir).map_err(|err| io_error(&dir, err))?;
            let source = dir.join(format!("{fixture}.g"));
            fs::copy(&committed, &source).map_err(|err| io_error(&committed, err))?;
            for thread in MEASURE_THREADS {
                for seed in MEASURE_SEEDS {
                    let out = root.join(format!("{fixture}-{prefix}-{thread}-{seed}.o"));
                    compile_object(glyim, &source, &out, thread, &[], Some(seed))?;
                    fixture_digests.push(sha256_file(&out)?);
                    cases += 1;
                }
            }
        }
        identical &= fixture_digests.windows(2).all(|pair| pair[0] == pair[1]);
        unique.extend(fixture_digests);
    }
    let _ = fs::remove_dir_all(&root);
    unique.sort();
    unique.dedup();
    let digest = sha256_bytes(unique.join("\n").as_bytes());
    Ok(DeterminismEvidence {
        threads: MEASURE_THREADS.to_vec(),
        seeds: MEASURE_SEEDS.to_vec(),
        path_prefixes: prefixes.iter().map(|p| (*p).to_string()).collect(),
        machines: vec![machine.to_string()],
        cases,
        identical,
        digest,
    })
}

/// Measures the RG-17 two-build reproducibility: compiles each fixture twice
/// from two independent source roots and compares the object digests.
///
/// # Errors
///
/// Any compiler launch/exit failure or filesystem error of the scratch
/// workspace.
pub fn measure_reproducibility(
    glyim: &Path,
    corpus: &Path,
) -> Result<ReproducibilityEvidence, BenchError> {
    let root = scratch_root("repro");
    let mut artifacts = Vec::new();
    for fixture in MEASURE_FIXTURES {
        let committed = corpus.join(format!("{fixture}.g"));
        let mut digests = Vec::new();
        for build in 0..2u64 {
            let dir = root.join(format!("{fixture}-build-{build}"));
            fs::create_dir_all(&dir).map_err(|err| io_error(&dir, err))?;
            let source = dir.join(format!("{fixture}.g"));
            fs::copy(&committed, &source).map_err(|err| io_error(&committed, err))?;
            let out = dir.join(format!("{fixture}.o"));
            compile_object(glyim, &source, &out, 4, &[], None)?;
            digests.push(sha256_file(&out)?);
        }
        artifacts.push(ReproducibilityArtifact {
            name: fixture.to_string(),
            digests,
        });
    }
    let _ = fs::remove_dir_all(&root);
    Ok(ReproducibilityEvidence {
        builds: 2,
        artifacts,
    })
}

/// Measures the RG-13 child peak RSS of the compiler compiling every
/// budgeted corpus program. Each program runs in a fresh `glyim-bench run`
/// child so `getrusage(RUSAGE_CHILDREN)` scopes the peak to that program.
///
/// # Errors
///
/// Any child launch/exit failure or report read/parse failure.
pub fn measure_memory(
    glyim: &Path,
    corpus: &Path,
    budgets: &BudgetFile,
) -> Result<Option<MemoryEvidence>, BenchError> {
    let root = scratch_root("rss");
    fs::create_dir_all(&root).map_err(|err| io_error(&root, err))?;
    let exe = std::env::current_exe().map_err(|err| BenchError::CommandLaunch {
        program: "glyim-bench".to_string(),
        detail: err.to_string(),
    })?;
    let mut entries = Vec::new();
    for (index, program) in MEASURE_MEMORY_PROGRAMS.iter().enumerate() {
        let source = corpus.join(format!("{program}.g"));
        let report_path = root.join(format!("rss-{index}.json"));
        let object_path = root.join(format!("rss-{index}.o"));
        let status = Command::new(&exe)
            .arg("run")
            .args(["--iterations", "1", "--warmup", "0", "--source", "wall"])
            .arg("--json")
            .arg(&report_path)
            .arg("--")
            .arg(glyim)
            .arg(&source)
            .args(["--emit=obj", "-o"])
            .arg(&object_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| BenchError::CommandLaunch {
                program: exe.display().to_string(),
                detail: err.to_string(),
            })?;
        if !status.success() {
            return Err(BenchError::ChildFailed {
                program: exe.display().to_string(),
                code: status.code(),
            });
        }
        let text = fs::read_to_string(&report_path).map_err(|err| io_error(&report_path, err))?;
        let report: BenchReport =
            serde_json::from_str(&text).map_err(|err| BenchError::ReportParse {
                detail: format!("{}: {err}", report_path.display()),
            })?;
        if let Some(rss_kb) = report.samples.first().and_then(|sample| sample.rss_kb) {
            entries.push(MemoryEntry {
                program: (*program).to_string(),
                peak_rss_kb: rss_kb,
                budget_rss_kb: rss_budget(budgets, program),
            });
        }
    }
    let _ = fs::remove_dir_all(&root);
    if entries.is_empty() {
        Ok(None)
    } else {
        Ok(Some(MemoryEvidence { entries }))
    }
}

/// Measures the RG-12 scaling exponent: for every generator family, compiles
/// generated programs at each size, fits the log-log wall-time law, and
/// reports the fitted exponent.
///
/// # Errors
///
/// Any corpus-generation, compiler, or filesystem failure of the scratch
/// workspace (a family that fails to compile is recorded with `None`).
pub fn measure_scaling(glyim: &Path, iterations: usize) -> Result<ScalingEvidence, BenchError> {
    let root = scratch_root("scale");
    fs::create_dir_all(&root).map_err(|err| io_error(&root, err))?;
    let iterations = iterations.max(1);
    let mut entries = Vec::new();
    for family in CorpusFamily::ALL {
        let mut samples = Vec::new();
        let mut failures = None;
        for size in MEASURE_SCALING_SIZES {
            let mut total_ns = 0u64;
            for iteration in 0..iterations {
                // Vary the seed per iteration so each sample is a fresh
                // compile (the whole-crate cache hits on repeated source).
                let program = generate(family, iteration as u64, size)?;
                let source = root.join(format!("{}-{size}-{iteration}.g", family.as_str()));
                fs::write(&source, &program.source).map_err(|err| io_error(&source, err))?;
                let out = root.join(format!("{}-{size}-{iteration}.o", family.as_str()));
                let start = Instant::now();
                if let Err(err) =
                    compile_object(glyim, &source, &out, 1, &program.compile_flags, None)
                {
                    failures = Some(err);
                    break;
                }
                total_ns += start.elapsed().as_nanos() as u64;
            }
            if failures.is_some() {
                break;
            }
            samples.push(ScalingSample {
                size: size as u64,
                mean_ns: total_ns as f64 / iterations as f64,
            });
        }
        let exponent = if failures.is_some() {
            None
        } else {
            fit_scaling(&samples).ok().map(|fit| fit.exponent)
        };
        entries.push(ScalingEntry {
            generator: family.as_str().to_string(),
            exponent,
            points: samples.len() as u64,
        });
    }
    let _ = fs::remove_dir_all(&root);
    Ok(ScalingEvidence { entries })
}

/// Loads and validates the committed budgets file.
///
/// # Errors
///
/// Unreadable file or an invalid `glyim.bench-budgets/1` document.
pub fn load_budgets(path: &Path) -> Result<BudgetFile, BenchError> {
    let text = fs::read_to_string(path).map_err(|err| BenchError::BudgetsRead {
        path: path.display().to_string(),
        detail: err.to_string(),
    })?;
    BudgetFile::from_toml_str(&text).map_err(|err| match err {
        BenchError::BudgetsParse { detail } => BenchError::BudgetsParse {
            detail: format!("{}: {detail}", path.display()),
        },
        other => other,
    })
}

/// The budget row key for a corpus program (`./glyim-<program>`).
fn budget_key(program: &str) -> String {
    format!("./glyim-{program}")
}

fn rss_budget(budgets: &BudgetFile, program: &str) -> Option<u64> {
    let key = budget_key(program);
    budgets
        .entries
        .iter()
        .find(|entry| entry.program == key)
        .and_then(|entry| entry.max_rss_kb)
}

/// Counts the LLVM IR instructions in emitted module text.
///
/// Every instruction inside a `define … {` body is emitted as an indented
/// line; labels and braces sit at column zero. Counting indented body lines
/// therefore gives the module's instruction total without parsing
/// instruction syntax, and it is deterministic because codegen is
/// deterministic (RG-04).
#[must_use]
pub fn count_llvm_ir_instructions(ir: &str) -> u64 {
    let mut count = 0u64;
    let mut in_function = false;
    for line in ir.lines() {
        if !in_function {
            in_function = line.starts_with("define ");
            continue;
        }
        let trimmed = line.trim();
        if trimmed == "}" {
            in_function = false;
            continue;
        }
        if line.starts_with(char::is_whitespace) && !trimmed.is_empty() && !trimmed.ends_with(':') {
            count += 1;
        }
    }
    count
}

/// Measures the RG-11 compile-time instruction proxy for the budgeted
/// corpus programs: the emitted LLVM IR instruction count per program.
///
/// This is the deterministic, host-independent instruction-count proxy
/// (`source = "llvm-ir"`): the same source produces the same IR on every
/// host, so budgets compare like with like even where `perf`/`callgrind`
/// are unavailable. A program whose IR emission fails keeps
/// `instructions_mean: None`; if none of the programs produces an IR count
/// the evidence falls back to `source = "wall"` so the gate reports
/// `unmeasured`.
///
/// # Errors
///
/// Any filesystem error of the scratch workspace.
pub fn measure_compile_time(
    glyim: &Path,
    corpus: &Path,
    budgets: &BudgetFile,
) -> Result<CompileTimeEvidence, BenchError> {
    let root = scratch_root("ct");
    fs::create_dir_all(&root).map_err(|err| io_error(&root, err))?;
    let mut entries = Vec::new();
    let mut measured_any = false;
    for (index, program) in MEASURE_MEMORY_PROGRAMS.iter().enumerate() {
        let key = budget_key(program);
        let budget = budgets
            .entries
            .iter()
            .find(|entry| entry.program == key)
            .and_then(|entry| entry.max_instructions_mean);
        let source_path = corpus.join(format!("{program}.g"));
        let ir_path = root.join(format!("ct-{index}.ll"));
        let instructions = match run_compiler(
            glyim,
            &[
                source_path.display().to_string(),
                "--emit=llvm-ir".to_string(),
                "-o".to_string(),
                ir_path.display().to_string(),
            ],
            None,
        ) {
            Ok(()) => {
                let ir = fs::read_to_string(&ir_path).map_err(|err| io_error(&ir_path, err))?;
                measured_any = true;
                Some(count_llvm_ir_instructions(&ir))
            }
            Err(_) => None,
        };
        entries.push(CompileTimeEntry {
            program: key,
            instructions_mean: instructions,
            budget_instructions: budget,
        });
    }
    let _ = fs::remove_dir_all(&root);
    Ok(CompileTimeEvidence {
        source: if measured_any {
            COMPILE_TIME_LLVM_IR_SOURCE.to_string()
        } else {
            "wall".to_string()
        },
        entries,
    })
}

fn probe_cc() -> bool {
    Command::new("cc")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Times one command `iterations` times after a warmup, requiring every
/// invocation to exit 0.
fn time_command(program: &Path, iterations: usize) -> Result<u64, BenchError> {
    let run = || -> Result<u64, BenchError> {
        let started = Instant::now();
        let status = Command::new(program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| BenchError::CommandLaunch {
                program: program.display().to_string(),
                detail: err.to_string(),
            })?;
        if !status.success() {
            return Err(BenchError::ChildFailed {
                program: program.display().to_string(),
                code: status.code(),
            });
        }
        Ok(started.elapsed().as_nanos() as u64)
    };
    run()?;
    let mut total = 0u128;
    for _ in 0..iterations.max(1) {
        total += u128::from(run()?);
    }
    Ok((total / iterations.max(1) as u128) as u64)
}

/// Measures the RG-15 generated-code performance: compiles each runtime
/// benchmark with `glyim --emit=exec -O2` and its C reference with
/// `cc -O2`, times both, and records the per-benchmark means.
///
/// When `cc` is unavailable the evidence records the missing reference with
/// no rows, which the gate renders as `unmeasured` naming the reference.
///
/// # Errors
///
/// Any compiler/reference launch or exit failure, or filesystem error of
/// the scratch workspace.
pub fn measure_runtime(
    glyim: &Path,
    runtime_bench: &Path,
    budgets: &BudgetFile,
    iterations: usize,
) -> Result<Option<RuntimeEvidence>, BenchError> {
    let max_geo_mean_ratio = budgets.runtime.as_ref().map(|r| r.max_geo_mean_ratio);
    if !probe_cc() {
        return Ok(Some(RuntimeEvidence {
            reference: format!("{RUNTIME_REFERENCE} (cc unavailable on this host)"),
            max_geo_mean_ratio,
            entries: Vec::new(),
        }));
    }
    let root = scratch_root("rt");
    fs::create_dir_all(&root).map_err(|err| io_error(&root, err))?;
    let mut entries = Vec::new();
    for program in RUNTIME_BENCH_PROGRAMS {
        let gam_source = runtime_bench.join(format!("{program}.g"));
        let c_source = runtime_bench.join(format!("{program}.c"));
        let gam_bin = root.join(format!("{program}-gam"));
        let c_bin = root.join(format!("{program}-c"));
        run_child(
            Command::new(glyim)
                .arg(&gam_source)
                .args(["--emit=exec", "-O2", "-o"])
                .arg(&gam_bin),
            glyim,
        )?;
        run_child(
            Command::new("cc")
                .arg("-O2")
                .arg(&c_source)
                .arg("-o")
                .arg(&c_bin),
            Path::new("cc"),
        )?;
        entries.push(RuntimeEntry {
            program: (*program).to_string(),
            mean_ns: time_command(&gam_bin, iterations)?,
            reference_mean_ns: time_command(&c_bin, iterations)?,
        });
    }
    let _ = fs::remove_dir_all(&root);
    Ok(Some(RuntimeEvidence {
        reference: RUNTIME_REFERENCE.to_string(),
        max_geo_mean_ratio,
        entries,
    }))
}

fn run_child(command: &mut Command, program: &Path) -> Result<(), BenchError> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| BenchError::CommandLaunch {
            program: program.display().to_string(),
            detail: err.to_string(),
        })?;
    if !status.success() {
        return Err(BenchError::ChildFailed {
            program: program.display().to_string(),
            code: status.code(),
        });
    }
    Ok(())
}

/// Runs the full measurement suite and returns the `glyim.bench-measurements/1`
/// document.
///
/// # Errors
///
/// Any error from the individual measurement procedures or the budgets load.
pub fn measure_all(options: &MeasureOptions) -> Result<Measurements, BenchError> {
    let budgets = load_budgets(&options.budgets)?;
    let determinism = measure_determinism(&options.glyim, &options.corpus, &options.machine)?;
    let reproducibility = measure_reproducibility(&options.glyim, &options.corpus)?;
    let compile_time = measure_compile_time(&options.glyim, &options.corpus, &budgets)?;
    let memory = measure_memory(&options.glyim, &options.corpus, &budgets)?;
    let runtime = measure_runtime(
        &options.glyim,
        &options.runtime_bench,
        &budgets,
        options.iterations,
    )?;
    let scaling = measure_scaling(&options.glyim, options.iterations)?;
    Ok(Measurements {
        schema: MEASUREMENTS_SCHEMA.to_string(),
        determinism: Some(determinism),
        compile_time: Some(compile_time),
        scaling: Some(scaling),
        memory,
        runtime,
        ide_latency: options.ide_latency.clone(),
        reproducibility: Some(reproducibility),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_document_round_trips() {
        let document = Measurements::empty();
        let json = document.to_json_pretty().expect("serialize");
        let parsed: Measurements = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, document);
    }

    #[test]
    fn missing_file_is_no_measurement_not_an_error() {
        let dir = tempfile::tempdir().expect("tmp");
        assert_eq!(load_measurements(dir.path()).expect("load"), None);
    }

    #[test]
    fn foreign_schema_is_an_error() {
        let dir = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(dir.path().join("perf")).expect("mkdir");
        fs::write(
            dir.path().join(MEASUREMENTS_PATH),
            "{\"schema\":\"glyim.bench-measurements/2\"}",
        )
        .expect("write");
        assert!(load_measurements(dir.path()).is_err());
    }

    #[test]
    fn runtime_section_round_trips() {
        let mut document = Measurements::empty();
        document.runtime = Some(RuntimeEvidence {
            reference: RUNTIME_REFERENCE.to_string(),
            max_geo_mean_ratio: Some(3.4),
            entries: vec![RuntimeEntry {
                program: "sum-mod".to_string(),
                mean_ns: 20,
                reference_mean_ns: 10,
            }],
        });
        let json = document.to_json_pretty().expect("serialize");
        let parsed: Measurements = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, document);
    }

    #[test]
    fn llvm_ir_instruction_count_counts_indented_body_lines_only() {
        let ir = r"; ModuleID = 'm'
declare void @ext()
define i32 @main() {
entry:
  %a = add i32 1, 2
  %b = mul i32 %a, 3
  ret i32 %b
}
define void @other() {
  ret void
}
";
        assert_eq!(count_llvm_ir_instructions(ir), 4);
        assert_eq!(count_llvm_ir_instructions(""), 0);
    }

    #[test]
    fn compile_time_evidence_round_trips_with_the_llvm_ir_source() {
        let mut document = Measurements::empty();
        document.compile_time = Some(CompileTimeEvidence {
            source: COMPILE_TIME_LLVM_IR_SOURCE.to_string(),
            entries: vec![CompileTimeEntry {
                program: "./glyim-wide-0-32".to_string(),
                instructions_mean: Some(227),
                budget_instructions: Some(454),
            }],
        });
        let json = document.to_json_pretty().expect("serialize");
        let parsed: Measurements = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, document);
    }

    #[test]
    fn unknown_field_is_an_error() {
        let dir = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(dir.path().join("perf")).expect("mkdir");
        fs::write(
            dir.path().join(MEASUREMENTS_PATH),
            format!("{{\"schema\":\"{MEASUREMENTS_SCHEMA}\",\"extra\":true}}"),
        )
        .expect("write");
        assert!(load_measurements(dir.path()).is_err());
    }
}
