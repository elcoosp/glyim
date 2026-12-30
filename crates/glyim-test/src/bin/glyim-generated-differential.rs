//! `glyim-generated-differential` — the M4.4 generated-program differential
//! driver (plan §6 M4.4; the RG-02 generated-program axis).
//!
//! Generates programs with `glyim-smith`, compiles each one through the real
//! `LlvmBackend` at the requested optimization levels, runs BOTH the native
//! binary and the MIR interpreter, and compares observable behaviour (exit
//! code + stdout). Every generated program also carries its recorded exit
//! checksum (`SmithProgram::expected_exit`), which is asserted against the
//! interpreter outcome — a generated program always asserts (§3.11).
//!
//! Usage:
//!
//! ```text
//! glyim-generated-differential [--programs N] [--seed-start S]
//!     [--sizes 1,6,24,48] [--opt-levels 0,2] [--evidence PATH]
//!     [--jobs N] [--batch N]
//! ```
//!
//! * `--programs` — generated programs per opt level (default `100`).
//! * `--seed-start` — first seed; program `i` uses seed `seed_start + i`
//!   (default `0`).
//! * `--opt-levels` — comma-separated LLVM opt levels (default `0,2`, the
//!   RG-02 criterion's `LLVM-O0` and `LLVM-O2`).
//! * `--evidence` — append one `glyim.differential-evidence/1` record per
//!   opt-level slice to this JSONL file (default: `GLYIM_DIFFERENTIAL_EVIDENCE`
//!   if set; unset means print only, no evidence written).
//! * `--jobs` — rayon worker threads (default: the host's core count).
//! * `--batch` — programs linked into one native executable (default `64`).
//!
//! Programs are compiled to object files individually; each batch of objects
//! is then linked into ONE native executable whose C dispatcher calls the
//! selected program's entry wrapper. Each program still runs in its own OS
//! process (one invocation with its own exit code and captured stdout), but
//! the per-program link and the host's first-exec validation of a brand-new
//! binary are amortized over the whole batch.
//!
//! The driver is deterministic in `(profile, seed, size)`: program `i` is
//! `profile = GeneratorProfile::ALL[i % 5]`, `seed = seed_start + i`,
//! `size = sizes[i % sizes.len()]`. Disagreements are bucketed by signature
//! (crash/mismatch class) so a big run reports a compact inventory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use glyim_smith::{GeneratorProfile, MAX_SIZE, SmithProgram, generate, masked_exit};
use glyim_test::harness::compiler::{PipelineCompiler, TestCompiler};
use glyim_test::harness::interpreter_runner::InterpRunner;
use glyim_test::harness::runner::{ProgramRunner, RunResult};
use glyim_test::mock::MockCodegen;
use rayon::prelude::*;

/// Wall-clock budget for one interpreter or native execution.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Programs linked into one batched native executable.
const DEFAULT_BATCH: usize = 64;

/// Differential evidence schema tag (mirrors `glyim.differential-evidence/1`).
const EVIDENCE_SCHEMA: &str = "glyim.differential-evidence/1";

/// Environment variable naming the differential evidence output path.
const EVIDENCE_ENV: &str = "GLYIM_DIFFERENTIAL_EVIDENCE";

/// The corpus tag a generated run records under: generated programs are
/// compile-and-run-success programs, i.e. the `run-pass` slice.
const GENERATED_CORPUS: &str = "run-pass";

#[derive(serde::Serialize)]
struct DifferentialEvidence<'a> {
    schema: &'a str,
    corpus: &'a str,
    opt_level: u8,
    compared: u32,
    disagreements: u32,
    interp_only: u32,
    skipped: u32,
    generated_programs: u64,
    finished_at: String,
}

/// Civil date for `days` since 1970-01-01 (Howard Hinnant's algorithm) as
/// `YYYY-MM-DD`; keeps the driver date conversion dependency-free.
fn iso_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn today_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    iso_date(secs.div_euclid(86_400))
}

/// One program's differential outcome.
struct Outcome {
    /// Both sides ran and were compared.
    compared: bool,
    /// No native executable was produced (no LLVM side to compare against).
    interp_only: bool,
    /// `(signature, detail)` pairs: the bucketed class and the full report.
    disagreements: Vec<(String, String)>,
}

impl Outcome {
    fn new() -> Self {
        Self {
            compared: false,
            interp_only: false,
            disagreements: Vec::new(),
        }
    }

    fn disagree(&mut self, signature: impl Into<String>, detail: impl Into<String>) {
        self.disagreements.push((signature.into(), detail.into()));
    }
}

/// Aggregated result of one batch.
struct BatchSummary {
    compared: usize,
    interp_only: usize,
    disagreements: Vec<(String, String)>,
}

/// Panic payload as a printable string.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&'static str>()
                .map(|s| (*s).to_string())
        })
        .unwrap_or_else(|| "<non-string panic payload>".to_string())
}

/// A program that compiled and ran under the interpreter; its object is ready
/// to be linked into a batch native executable.
struct NativeReady {
    label: String,
    object: Vec<u8>,
    interp: RunResult,
    expected_exit: i32,
}

/// One native-side outcome parsed from the batch dispatcher's framed protocol.
struct NativeRun {
    exit_code: Option<i32>,
    stdout: String,
    timed_out: bool,
}

/// Compiles one generated program to an object file and runs the interpreter
/// side. On a hard failure (write/compile/panic/interp-only) the completed
/// `Outcome` is returned instead.
fn prepare_program(
    program: &SmithProgram,
    label: &str,
    opt_level: u8,
    compiler: &PipelineCompiler,
    source_path: &Path,
) -> Result<NativeReady, Outcome> {
    let mut outcome = Outcome::new();

    if let Err(err) = std::fs::write(source_path, &program.source) {
        outcome.disagree(
            "write-error",
            format!("{label}: cannot stage source: {err}"),
        );
        return Err(outcome);
    }

    let flags = vec![format!("--opt-level={opt_level}")];
    let file_id = glyim_span::FileId::from_usize(0);
    let compile_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compiler.compile(&program.source, source_path, file_id, &flags)
    }));
    let out = match compile_result {
        Ok(out) => out,
        Err(payload) => {
            let msg = panic_message(payload.as_ref());
            outcome.disagree(
                "llvm-compile-panic",
                format!(
                    "{label}: LLVM backend panicked at -O{opt_level}: {}",
                    msg.lines().next().unwrap_or("")
                ),
            );
            return Err(outcome);
        }
    };

    let errs: Vec<String> = out
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    if !errs.is_empty() {
        outcome.disagree(
            "compile-error",
            format!("{label}: compile errors at -O{opt_level}: {errs:?}"),
        );
        return Err(outcome);
    }

    let Some(ty_ctx) = out.ty_ctx.clone() else {
        outcome.disagree("no-ty-ctx", format!("{label}: no ty_ctx produced"));
        return Err(outcome);
    };

    let interp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        InterpRunner::new(out.mir_bodies.clone(), ty_ctx, out.entry_main).run(TIMEOUT)
    })) {
        Ok(r) => r,
        Err(payload) => {
            let msg = panic_message(payload.as_ref());
            outcome.disagree(
                "interp-panic",
                format!(
                    "{label}: interpreter panicked: {}",
                    msg.lines().next().unwrap_or("")
                ),
            );
            return Err(outcome);
        }
    };

    let Some(object) = out.object_bytes.clone() else {
        outcome.interp_only = true;
        return Err(outcome);
    };

    Ok(NativeReady {
        label: label.to_string(),
        object,
        interp,
        expected_exit: program.expected_exit,
    })
}

/// Compares the native run of a prepared program against its interpreter run.
fn compare_native(ready: &NativeReady, opt_level: u8, native: &NativeRun) -> Outcome {
    let mut outcome = Outcome::new();
    let label = &ready.label;

    if native.timed_out || ready.interp.timed_out {
        outcome.disagree(
            "timeout",
            format!(
                "{label}: timeout at -O{opt_level} (interp={}, llvm={})",
                ready.interp.timed_out, native.timed_out
            ),
        );
        return outcome;
    }

    outcome.compared = true;

    // The generated program carries its own oracle: the interpreter's exit
    // must equal the checksum smith simulated while emitting.
    let expected = masked_exit(ready.expected_exit);
    if ready.interp.exit_code != Some(expected) {
        outcome.disagree(
            "checksum-mismatch",
            format!(
                "{label}: checksum mismatch at -O{opt_level} (expected {expected}, interp={:?})",
                ready.interp.exit_code
            ),
        );
    }
    if native.exit_code != ready.interp.exit_code {
        outcome.disagree(
            "exit-mismatch",
            format!(
                "{label}: exit mismatch at -O{opt_level} (interp={:?}, llvm={:?})",
                ready.interp.exit_code, native.exit_code
            ),
        );
    }
    if native.stdout != ready.interp.stdout {
        outcome.disagree(
            "stdout-mismatch",
            format!(
                "{label}: stdout mismatch at -O{opt_level}\n    interp: {:?}\n    llvm:   {:?}",
                ready.interp.stdout, native.stdout
            ),
        );
    }
    outcome
}

/// Locates an LLVM tool next to the LLVM distribution the backend was built
/// against (same lookup order as the CLI linker helper).
fn find_llvm_tool(name: &str) -> PathBuf {
    if let Ok(prefix) = std::env::var("LLVM_SYS_231_PREFIX") {
        let candidate = PathBuf::from(prefix).join("bin").join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    if let Ok(output) = Command::new("llvm-config").arg("--bindir").output()
        && output.status.success()
    {
        let dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let candidate = PathBuf::from(dir).join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from(name)
}

/// Fixed-width base62 tag (no leading zero requirement is not needed: always
/// prefixed by a letter at the call site).
fn base62(mut n: usize, width: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut out = vec![b'0'; width];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[n % 62];
        n /= 62;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Renames every externally defined symbol of a Mach-O object in place (within
/// the existing string-table slots) so objects from different programs can be
/// linked together. The program's `_main` wrapper becomes a unique short
/// entry symbol; every `__glyim_*` symbol gets a batch-unique prefix.
///
/// Returns the C name of the entry symbol. An `Err` means the caller should
/// fall back to the `llvm-nm`/`llvm-objcopy` path.
fn patch_macho_symbols(object: &mut [u8], dispatch_idx: usize) -> Result<String, String> {
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const LC_SYMTAB: u32 = 0x2;
    if read_u32(object, 0) != Some(MH_MAGIC_64) {
        return Err("not a Mach-O 64 object".to_string());
    }
    let ncmds = read_u32(object, 16).ok_or("truncated Mach-O header")? as usize;
    let mut offset = 32usize;
    let mut symtab: Option<(usize, usize, usize, usize)> = None;
    for _ in 0..ncmds {
        let cmd = read_u32(object, offset).ok_or("truncated load command")?;
        let cmdsize = read_u32(object, offset + 4).ok_or("truncated load command")? as usize;
        if cmdsize < 8 {
            return Err("malformed load command size".to_string());
        }
        if cmd == LC_SYMTAB {
            let symoff = read_u32(object, offset + 8).ok_or("truncated symtab")? as usize;
            let nsyms = read_u32(object, offset + 12).ok_or("truncated symtab")? as usize;
            let stroff = read_u32(object, offset + 16).ok_or("truncated symtab")? as usize;
            let strsize = read_u32(object, offset + 20).ok_or("truncated symtab")? as usize;
            symtab = Some((symoff, nsyms, stroff, strsize));
        }
        offset += cmdsize;
    }
    let (symoff, nsyms, stroff, strsize) =
        symtab.ok_or_else(|| "object has no symbol table".to_string())?;
    if symoff + nsyms * 16 > object.len() || stroff + strsize > object.len() {
        return Err("symbol table out of bounds".to_string());
    }

    let tag = base62(dispatch_idx, 3);
    let entry_c = format!("e{tag}");
    let entry_macho = format!("_{entry_c}");
    let glyim_prefix = format!("_x{tag}_");
    let other_prefix = format!("_x{tag}_");

    let mut patches: Vec<(usize, String, String)> = Vec::new();
    let mut saw_entry = false;
    for i in 0..nsyms {
        let base = symoff + i * 16;
        let strx = read_u32(object, base).ok_or("truncated nlist")? as usize;
        let n_type = object[base + 4];
        // Only externally visible, defined symbols participate in linking.
        if (n_type & 0xe0) != 0 || (n_type & 0x01) == 0 || (n_type & 0x0e) == 0 {
            continue;
        }
        let name_start = stroff + strx;
        if name_start >= stroff + strsize {
            return Err("symbol name out of bounds".to_string());
        }
        let rel_end = object[name_start..stroff + strsize]
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated symbol name")?;
        let old = String::from_utf8_lossy(&object[name_start..name_start + rel_end]).into_owned();
        let new = if old == "_main" {
            saw_entry = true;
            entry_macho.clone()
        } else if let Some(rest) = old.strip_prefix("___glyim_") {
            format!("{glyim_prefix}{rest}")
        } else if let Some(rest) = old.strip_prefix('_') {
            format!("{other_prefix}{rest}")
        } else {
            return Err(format!("unexpected Mach-O symbol {old:?}"));
        };
        if new.len() > old.len() {
            return Err(format!("symbol rename does not fit: {old:?} -> {new:?}"));
        }
        patches.push((name_start, old, new));
    }
    if !saw_entry {
        return Err("object has no _main entry symbol".to_string());
    }
    for (start, old, new) in patches {
        let bytes = new.as_bytes();
        object[start..start + bytes.len()].copy_from_slice(bytes);
        let zero_from = start + bytes.len();
        let zero_to = start + old.len();
        object[zero_from..zero_to].fill(0);
    }
    Ok(entry_c)
}

/// Fallback rename via the LLVM toolchain (used on non-Mach-O hosts).
fn rename_object_symbols_with_tools(
    nm: &Path,
    objcopy: &Path,
    object: &Path,
    dispatch_idx: usize,
) -> Result<String, String> {
    use std::fmt::Write as _;
    let listed = Command::new(nm)
        .args(["--defined-only", "--extern-only", "--format=posix"])
        .arg(object)
        .output()
        .map_err(|e| format!("cannot run {}: {e}", nm.display()))?;
    if !listed.status.success() {
        return Err(format!(
            "llvm-nm failed on {}: {}",
            object.display(),
            String::from_utf8_lossy(&listed.stderr)
        ));
    }
    let entry_symbol = format!("glyim_diff_entry_{dispatch_idx}");
    let prefix = format!("glyim_diff_obj{dispatch_idx}_");
    let text = String::from_utf8_lossy(&listed.stdout);
    let mut redef = String::new();
    for line in text.lines() {
        let Some(symbol) = line.split_whitespace().next() else {
            continue;
        };
        let target = if symbol == "main" {
            entry_symbol.clone()
        } else {
            format!("{prefix}{symbol}")
        };
        let _ = writeln!(redef, "{symbol} {target}");
    }
    let redef_path = object.with_extension("redef");
    std::fs::write(&redef_path, redef)
        .map_err(|e| format!("cannot write {}: {e}", redef_path.display()))?;
    let renamed = object.with_extension("ren");
    let status = Command::new(objcopy)
        .arg(format!("--redefine-syms={}", redef_path.display()))
        .arg(object)
        .arg(&renamed)
        .output()
        .map_err(|e| format!("cannot run {}: {e}", objcopy.display()))?;
    if !status.status.success() {
        return Err(format!(
            "llvm-objcopy failed on {}: {}",
            object.display(),
            String::from_utf8_lossy(&status.stderr)
        ));
    }
    std::fs::rename(&renamed, object)
        .map_err(|e| format!("cannot replace {}: {e}", object.display()))?;
    Ok(entry_symbol)
}

/// Links the objects of one batch into a single native executable with a C
/// dispatcher that forks one child per program and emits a framed result.
fn build_batch_executable(dir: &Path, ready: &[(usize, NativeReady)]) -> Result<PathBuf, String> {
    use std::fmt::Write as _;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;

    let mut objects: Vec<PathBuf> = Vec::with_capacity(ready.len());
    let mut entry_symbols: Vec<String> = Vec::with_capacity(ready.len());
    let mut use_tools = cfg!(not(target_os = "macos"));
    for (dispatch_idx, (_, prep)) in ready.iter().enumerate() {
        let object_path = dir.join(format!("p{dispatch_idx}.o"));
        let mut bytes = prep.object.clone();
        let symbol = if use_tools {
            std::fs::write(&object_path, &bytes)
                .map_err(|e| format!("cannot write {}: {e}", object_path.display()))?;
            let nm = find_llvm_tool("llvm-nm");
            let objcopy = find_llvm_tool("llvm-objcopy");
            rename_object_symbols_with_tools(&nm, &objcopy, &object_path, dispatch_idx)?
        } else {
            match patch_macho_symbols(&mut bytes, dispatch_idx) {
                Ok(symbol) => {
                    std::fs::write(&object_path, &bytes)
                        .map_err(|e| format!("cannot write {}: {e}", object_path.display()))?;
                    symbol
                }
                Err(_) => {
                    use_tools = true;
                    std::fs::write(&object_path, &bytes)
                        .map_err(|e| format!("cannot write {}: {e}", object_path.display()))?;
                    let nm = find_llvm_tool("llvm-nm");
                    let objcopy = find_llvm_tool("llvm-objcopy");
                    rename_object_symbols_with_tools(&nm, &objcopy, &object_path, dispatch_idx)?
                }
            }
        };
        entry_symbols.push(symbol);
        objects.push(object_path);
    }

    let mut dispatcher = String::from(
        "#include <stdlib.h>\n#include <stdio.h>\n#include <unistd.h>\n#include <sys/wait.h>\n\
         #include <errno.h>\n#include <signal.h>\n#include <string.h>\n",
    );
    for symbol in &entry_symbols {
        let _ = writeln!(dispatcher, "int {symbol}(void);");
    }
    dispatcher.push_str(
        r"
static void emit_all(int fd, const char *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, buf + off, len - off);
        if (n <= 0) {
            if (n < 0 && errno == EINTR) continue;
            break;
        }
        off += (size_t)n;
    }
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    int timeout = atoi(argv[1]);
    for (int a = 2; a < argc; a++) {
        int idx = atoi(argv[a]);
        int fds[2];
        if (pipe(fds) != 0) return 5;
        pid_t pid = fork();
        if (pid < 0) return 6;
        if (pid == 0) {
            close(fds[0]);
            if (dup2(fds[1], 1) < 0) _exit(126);
            close(fds[1]);
            if (timeout > 0) alarm((unsigned)timeout);
            int rc;
            switch (idx) {
",
    );
    for (dispatch_idx, symbol) in entry_symbols.iter().enumerate() {
        let _ = writeln!(
            dispatcher,
            "                case {dispatch_idx}: rc = {symbol}(); break;"
        );
    }
    dispatcher.push_str(
        r#"                default: rc = 3; break;
            }
            fflush(stdout);
            _exit(rc & 0xff);
        }
        close(fds[1]);
        size_t cap = 4096, len = 0;
        char *buf = malloc(cap);
        if (!buf) return 7;
        for (;;) {
            if (len == cap) {
                cap *= 2;
                char *grown = realloc(buf, cap);
                if (!grown) return 7;
                buf = grown;
            }
            ssize_t n = read(fds[0], buf + len, cap - len);
            if (n < 0 && errno == EINTR) continue;
            if (n <= 0) break;
            len += (size_t)n;
        }
        close(fds[0]);
        int status = 0;
        waitpid(pid, &status, 0);
        int code = -1, timed_out = 0;
        if (WIFEXITED(status)) {
            code = WEXITSTATUS(status);
        } else if (WIFSIGNALED(status) && WTERMSIG(status) == SIGALRM) {
            timed_out = 1;
        }
        char hdr[160];
        int hn = snprintf(hdr, sizeof hdr, "@@G %d %d %d %zu\n", idx, code, timed_out, len);
        emit_all(1, hdr, (size_t)hn);
        emit_all(1, buf, len);
        free(buf);
    }
    return 0;
}
"#,
    );

    let dispatcher_c = dir.join("dispatcher.c");
    std::fs::write(&dispatcher_c, dispatcher)
        .map_err(|e| format!("cannot write {}: {e}", dispatcher_c.display()))?;
    let dispatcher_o = dir.join("dispatcher.o");
    let compiled = Command::new("cc")
        .arg("-c")
        .arg(&dispatcher_c)
        .arg("-o")
        .arg(&dispatcher_o)
        .output()
        .map_err(|e| format!("cannot invoke cc for dispatcher: {e}"))?;
    if !compiled.status.success() {
        return Err(format!(
            "dispatcher compile failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        ));
    }

    let runtime_lib = glyim_cli::linker::find_runtime_staticlib()
        .ok_or_else(|| "no runtime staticlib found (set GLYIM_RUNTIME_LIB)".to_string())?;
    let mut link_args = glyim_cli::linker::LinkArgs::default();
    link_args.objects.extend(objects);
    link_args.objects.push(runtime_lib);
    let exe = dir.join("batch_exe");
    glyim_cli::linker::link_with_args(&dispatcher_o, &exe, &link_args, None, None)
        .map_err(|e| format!("batch link failed: {e}"))?;
    Ok(exe)
}

/// Parses the dispatcher's framed output into one [`NativeRun`] per program,
/// indexed by the dispatch index.
fn parse_batch_results(output: &str, count: usize) -> Result<Vec<NativeRun>, String> {
    let bytes = output.as_bytes();
    let mut runs: Vec<Option<NativeRun>> = (0..count).map(|_| None).collect();
    let mut pos = 0usize;
    let mut parsed = 0usize;
    while pos < bytes.len() {
        if !bytes[pos..].starts_with(b"@@G ") {
            return Err(format!("unexpected dispatcher output at byte {pos}"));
        }
        let line_end = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|rel| pos + rel)
            .ok_or("unterminated dispatcher header")?;
        let header = String::from_utf8_lossy(&bytes[pos + 4..line_end]);
        let fields: Vec<&str> = header.split_whitespace().collect();
        if fields.len() != 4 {
            return Err(format!("malformed dispatcher header {header:?}"));
        }
        let idx: usize = fields[0]
            .parse()
            .map_err(|_| "bad dispatch index".to_string())?;
        let code: i32 = fields[1].parse().map_err(|_| "bad exit code".to_string())?;
        let timed_out: i32 = fields[2]
            .parse()
            .map_err(|_| "bad timeout flag".to_string())?;
        let len: usize = fields[3]
            .parse()
            .map_err(|_| "bad stdout length".to_string())?;
        let data_start = line_end + 1;
        let data_end = data_start
            .checked_add(len)
            .ok_or("stdout length overflow")?;
        if data_end > bytes.len() {
            return Err("truncated dispatcher stdout payload".to_string());
        }
        if idx >= count {
            return Err(format!("dispatch index {idx} out of range"));
        }
        runs[idx] = Some(NativeRun {
            exit_code: if code < 0 { None } else { Some(code) },
            stdout: String::from_utf8_lossy(&bytes[data_start..data_end]).into_owned(),
            timed_out: timed_out != 0,
        });
        pos = data_end;
        parsed += 1;
    }
    if parsed != count {
        return Err(format!("dispatcher returned {parsed} of {count} results"));
    }
    runs.into_iter()
        .map(|r| r.ok_or_else(|| "missing dispatcher result".to_string()))
        .collect()
}

/// Inputs shared by every batch of one differential run.
struct BatchJob<'a> {
    batch_indices: &'a [u64],
    opt_level: u8,
    seed_start: u64,
    sizes: &'a [usize],
    compiler: &'a PipelineCompiler,
    workdir: &'a Path,
    batch_number: usize,
    progress: &'a AtomicU64,
}

/// Runs one batch: compile + interpret each program, link the batch once, and
/// execute every program from the shared executable.
fn run_batch(job: BatchJob<'_>) -> Result<BatchSummary, String> {
    let BatchJob {
        batch_indices,
        opt_level,
        seed_start,
        sizes,
        compiler,
        workdir,
        batch_number,
        progress,
    } = job;
    let mut outcomes: Vec<Outcome> = batch_indices.iter().map(|_| Outcome::new()).collect();
    let mut ready: Vec<(usize, NativeReady)> = Vec::new();

    for (slot, &i) in batch_indices.iter().enumerate() {
        let profile = GeneratorProfile::ALL[(i % 5) as usize];
        let size = sizes[(i as usize) % sizes.len()];
        let seed = seed_start + i;
        let program = generate(profile, seed, size).map_err(|err| {
            format!(
                "generate {} seed={seed} size={size}: {err}",
                profile.as_str()
            )
        })?;
        let label = format!("{} seed={seed} size={size}", profile.as_str());
        let source_path = workdir.join(format!("gen_{opt_level}_{i}.g"));
        match prepare_program(&program, &label, opt_level, compiler, &source_path) {
            Ok(prep) => ready.push((slot, prep)),
            Err(outcome) => outcomes[slot] = outcome,
        }
        let _ = std::fs::remove_file(&source_path);
    }

    if !ready.is_empty() {
        let dir = workdir.join(format!("batch_{opt_level}_{batch_number}"));
        match build_batch_executable(&dir, &ready) {
            Ok(exe) => {
                let batch_timeout = TIMEOUT.saturating_mul(ready.len() as u32 + 1);
                let mut runner = ProgramRunner::new(&exe).arg(TIMEOUT.as_secs().to_string());
                for dispatch_idx in 0..ready.len() {
                    runner = runner.arg(dispatch_idx.to_string());
                }
                let batch = runner.run(batch_timeout);
                let parsed = if batch.timed_out {
                    Err("batch dispatcher timed out".to_string())
                } else {
                    parse_batch_results(&batch.stdout, ready.len())
                };
                match parsed {
                    Ok(runs) => {
                        for (dispatch_idx, (slot, prep)) in ready.iter().enumerate() {
                            outcomes[*slot] = compare_native(prep, opt_level, &runs[dispatch_idx]);
                        }
                    }
                    Err(err) => {
                        for (slot, prep) in &ready {
                            let mut outcome = Outcome::new();
                            outcome.disagree(
                                "native-run-error",
                                format!("{}: at -O{opt_level}: {err}", prep.label),
                            );
                            outcomes[*slot] = outcome;
                        }
                    }
                }
            }
            Err(err) => {
                for (slot, prep) in &ready {
                    let mut outcome = Outcome::new();
                    outcome.disagree(
                        "link-error",
                        format!("{}: batch link failed at -O{opt_level}: {err}", prep.label),
                    );
                    outcomes[*slot] = outcome;
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    let mut summary = BatchSummary {
        compared: 0,
        interp_only: 0,
        disagreements: Vec::new(),
    };
    for outcome in outcomes {
        if outcome.compared {
            summary.compared += 1;
        }
        if outcome.interp_only {
            summary.interp_only += 1;
        }
        summary.disagreements.extend(outcome.disagreements);
    }
    progress.fetch_add(batch_indices.len() as u64, Ordering::Relaxed);
    Ok(summary)
}

/// Appends one differential-evidence record for a generated-program slice.
fn emit_evidence(
    path: Option<&Path>,
    opt_level: u8,
    compared: usize,
    disagreements: usize,
    interp_only: usize,
) {
    let Some(path) = path else {
        return;
    };
    let record = DifferentialEvidence {
        schema: EVIDENCE_SCHEMA,
        corpus: GENERATED_CORPUS,
        opt_level,
        compared: u32::try_from(compared).unwrap_or(u32::MAX),
        disagreements: u32::try_from(disagreements).unwrap_or(u32::MAX),
        interp_only: u32::try_from(interp_only).unwrap_or(u32::MAX),
        skipped: 0,
        generated_programs: compared as u64,
        finished_at: today_iso(),
    };
    let Ok(mut line) = serde_json::to_string(&record) else {
        eprintln!("generated-differential: cannot serialize evidence record");
        return;
    };
    line.push('\n');
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()));
    if let Err(err) = written {
        eprintln!(
            "generated-differential: cannot write evidence to {}: {err}",
            path.display()
        );
    }
}

fn parse_u64(flag: &str, value: Option<String>) -> u64 {
    match value {
        Some(v) => match v.parse() {
            Ok(n) => n,
            Err(_) => {
                eprintln!("{flag} expects a non-negative integer, got {v:?}");
                std::process::exit(2);
            }
        },
        None => {
            eprintln!("{flag} requires a value");
            std::process::exit(2);
        }
    }
}

fn parse_list<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Vec<T> {
    let Some(value) = value else {
        eprintln!("{flag} requires a value");
        std::process::exit(2);
    };
    let parsed: Vec<T> = value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match part.parse() {
            Ok(v) => v,
            Err(_) => {
                eprintln!("{flag} has an invalid element: {part:?}");
                std::process::exit(2);
            }
        })
        .collect();
    if parsed.is_empty() {
        eprintln!("{flag} must name at least one value");
        std::process::exit(2);
    }
    parsed
}

fn usage() -> String {
    "usage: glyim-generated-differential [--programs N] [--seed-start S] \
     [--sizes 1,6,24,48] [--opt-levels 0,2] [--evidence PATH] [--jobs N] \
     [--batch N]"
        .to_string()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut programs: u64 = 100;
    let mut seed_start: u64 = 0;
    let mut sizes: Vec<usize> = vec![1, 6, 24, 48];
    let mut opt_levels: Vec<u8> = vec![0, 2];
    let mut evidence: Option<PathBuf> = std::env::var(EVIDENCE_ENV).ok().map(PathBuf::from);
    let mut jobs: Option<usize> = None;
    let mut batch_size: usize = DEFAULT_BATCH;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--programs" => programs = parse_u64("--programs", args.next()),
            "--seed-start" => seed_start = parse_u64("--seed-start", args.next()),
            "--sizes" => sizes = parse_list("--sizes", args.next()),
            "--opt-levels" => opt_levels = parse_list("--opt-levels", args.next()),
            "--evidence" => match args.next() {
                Some(p) => evidence = Some(PathBuf::from(p)),
                None => {
                    eprintln!("--evidence requires a path");
                    std::process::exit(2);
                }
            },
            "--jobs" => {
                let n = parse_u64("--jobs", args.next());
                jobs = Some(usize::try_from(n).unwrap_or(1));
            }
            "--batch" => {
                let n = parse_u64("--batch", args.next());
                batch_size = usize::try_from(n).unwrap_or(1).max(1);
            }
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}\n{}", usage());
                std::process::exit(2);
            }
        }
    }

    if let Some(max) = sizes.iter().max() {
        if *max > MAX_SIZE || *max == 0 {
            eprintln!("--sizes must lie within 1..={MAX_SIZE}");
            std::process::exit(2);
        }
    }
    if let Some(n) = jobs {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global();
    }

    let workdir = tempfile::tempdir()?;
    let compiler = PipelineCompiler::new(Arc::new(MockCodegen::new()))
        .with_real_llvm()
        .with_object_only();

    let batches: Vec<Vec<u64>> = (0..programs)
        .collect::<Vec<u64>>()
        .chunks(batch_size)
        .map(|chunk| chunk.to_vec())
        .collect();

    for opt_level in opt_levels {
        let started = Instant::now();
        let progress = Arc::new(AtomicU64::new(0));
        let stop_progress = Arc::new(AtomicBool::new(false));
        let progress_thread = {
            let progress = Arc::clone(&progress);
            let stop_progress = Arc::clone(&stop_progress);
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(30));
                    if stop_progress.load(Ordering::Relaxed) {
                        break;
                    }
                    let done = progress.load(Ordering::Relaxed);
                    let elapsed = started.elapsed().as_secs_f64();
                    let rate = if elapsed > 0.0 {
                        done as f64 / elapsed
                    } else {
                        0.0
                    };
                    eprintln!(
                        "progress[-O{opt_level}]: done={done}/{programs} elapsed={elapsed:.0}s \
                         rate={rate:.1}/s"
                    );
                }
            })
        };
        let summaries: Result<Vec<BatchSummary>, String> = batches
            .par_iter()
            .enumerate()
            .map(|(batch_number, batch)| {
                run_batch(BatchJob {
                    batch_indices: batch,
                    opt_level,
                    seed_start,
                    sizes: &sizes,
                    compiler: &compiler,
                    workdir: workdir.path(),
                    batch_number,
                    progress: &progress,
                })
            })
            .collect();
        stop_progress.store(true, Ordering::Relaxed);
        let _ = progress_thread.join();
        let summaries = summaries?;

        let mut compared = 0usize;
        let mut interp_only = 0usize;
        let mut disagreements: Vec<String> = Vec::new();
        let mut buckets: BTreeMap<String, usize> = BTreeMap::new();
        for summary in summaries {
            compared += summary.compared;
            interp_only += summary.interp_only;
            for (signature, detail) in summary.disagreements {
                *buckets.entry(signature).or_insert(0) += 1;
                disagreements.push(detail);
            }
        }

        let elapsed = started.elapsed();
        let rate = if elapsed.as_secs_f64() > 0.0 {
            compared as f64 / elapsed.as_secs_f64()
        } else {
            0.0
        };
        let eta_hours = if rate > 0.0 {
            1_000_000.0 / rate / 3600.0
        } else {
            f64::INFINITY
        };
        eprintln!(
            "generated-differential[-O{opt_level}]: programs={programs} compared={compared} \
             disagreements={} interp_only={interp_only} elapsed={:.1}s rate={rate:.1}/s \
             1M_eta={eta_hours:.1}h",
            disagreements.len(),
            elapsed.as_secs_f64()
        );
        for (signature, count) in &buckets {
            eprintln!("  bucket[{signature}] x{count}");
        }
        for d in &disagreements {
            eprintln!("  disagreement: {d}");
        }
        emit_evidence(
            evidence.as_deref(),
            opt_level,
            compared,
            disagreements.len(),
            interp_only,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base62_is_fixed_width_and_unique() {
        assert_eq!(base62(0, 3), "000");
        assert_eq!(base62(61, 3), "00Z");
        assert_eq!(base62(62, 3), "010");
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..64 {
            let tag = base62(i, 3);
            assert_eq!(tag.len(), 3);
            assert!(seen.insert(tag));
        }
    }

    #[test]
    fn parse_batch_results_reads_framed_records() {
        let output = "@@G 0 0 0 2\nhi@@G 1 7 0 0\n@@G 2 -1 1 4\nboom";
        let runs = parse_batch_results(output, 3).expect("parse");
        assert_eq!(runs[0].exit_code, Some(0));
        assert_eq!(runs[0].stdout, "hi");
        assert!(!runs[0].timed_out);
        assert_eq!(runs[1].exit_code, Some(7));
        assert_eq!(runs[1].stdout, "");
        assert_eq!(runs[2].exit_code, None);
        assert!(runs[2].timed_out);
        assert_eq!(runs[2].stdout, "boom");
    }

    #[test]
    fn parse_batch_results_rejects_truncated_or_missing() {
        assert!(parse_batch_results("@@G 0 0 0 5\nhi", 1).is_err());
        assert!(parse_batch_results("", 1).is_err());
        assert!(parse_batch_results("@@G 3 0 0 0\n", 2).is_err());
    }
}
