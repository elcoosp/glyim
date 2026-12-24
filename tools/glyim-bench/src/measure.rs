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

use crate::corpus::{CorpusFamily, generate};
use crate::error::BenchError;
use crate::report::BenchReport;
use crate::scaling::{ScalingSample, fit_scaling};

/// Schema tag pinned for the measurements document.
pub const MEASUREMENTS_SCHEMA: &str = "glyim.bench-measurements/1";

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
    /// Counter source the counts came from (`perf`, `callgrind`, or `wall`
    /// when no instruction counter is available on the host).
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
    /// Mean retired instructions, when an instruction counter measured it.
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
pub fn measure_memory(glyim: &Path, corpus: &Path) -> Result<Option<MemoryEvidence>, BenchError> {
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
                budget_rss_kb: None,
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

/// Runs the full measurement suite and returns the `glyim.bench-measurements/1`
/// document. Instruction counts are not produced here: without `perf` /
/// `callgrind` there is no honest instruction number to record.
///
/// # Errors
///
/// Any error from the individual measurement procedures.
pub fn measure_all(options: &MeasureOptions) -> Result<Measurements, BenchError> {
    let determinism = measure_determinism(&options.glyim, &options.corpus, &options.machine)?;
    let reproducibility = measure_reproducibility(&options.glyim, &options.corpus)?;
    let memory = measure_memory(&options.glyim, &options.corpus)?;
    let scaling = measure_scaling(&options.glyim, options.iterations)?;
    Ok(Measurements {
        schema: MEASUREMENTS_SCHEMA.to_string(),
        determinism: Some(determinism),
        compile_time: None,
        scaling: Some(scaling),
        memory,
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
