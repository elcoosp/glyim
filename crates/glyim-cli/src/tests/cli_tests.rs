use crate::{CliArgs, run_with_args};
use clap::Parser;
use std::io::Write;
use tempfile::NamedTempFile;

/// S20-T01: Compile valid file → exit 0
#[test]
fn test_compile_valid_file() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();
    let args = CliArgs {
        input: path.to_path_buf(),
        output: None,
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(
        result.is_ok(),
        "Expected compilation to succeed, got: {result:?}"
    );
}

/// S20-T02: Compile invalid file → exit 1
#[test]
fn test_compile_invalid_file() {
    let mut tmp = NamedTempFile::new().unwrap();
    write!(tmp, "fn main() {{").unwrap();
    let path = tmp.into_temp_path();
    let args = CliArgs {
        input: path.to_path_buf(),
        output: None,
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_err(), "Expected compilation to fail");
}

/// S20-T03: --help
#[test]
fn test_help_flag() {
    let result = CliArgs::try_parse_from(["glyim", "--help"]);
    assert!(result.is_err());
    let err = result.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Usage:") || msg.contains("glyim"));
}

/// S20-T04: Missing input → error
#[test]
fn test_missing_input() {
    let result = CliArgs::try_parse_from(["glyim"]);
    assert!(
        result.is_err(),
        "Expected error for missing required argument"
    );
}

/// S20-T05: --backend bytecode
#[test]
fn test_backend_bytecode_flag() {
    let args = CliArgs::try_parse_from(["glyim", "--backend", "bytecode", "input.g"]).unwrap();
    assert_eq!(args.backend, "bytecode");
}

/// S20-T06: --emit mir flag
#[test]
fn test_emit_mir_flag() {
    let args = CliArgs::try_parse_from(["glyim", "--emit", "mir", "input.g"]).unwrap();
    assert_eq!(args.emit, "mir");
}

/// S20-T07: --emit llvm-ir flag
#[test]
fn test_emit_llvm_ir_flag() {
    let args = CliArgs::try_parse_from(["glyim", "--emit", "llvm-ir", "input.g"]).unwrap();
    assert_eq!(args.emit, "llvm-ir");
}

/// §18.3: --emit=asm produces a `.s` assembly file containing recognizable
/// host assembly (a function epilogue `ret` instruction at minimum).
#[test]
fn test_emit_asm_produces_assembly_file() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let src = tmp.into_temp_path();

    let out_dir = tempfile::tempdir().unwrap();
    let asm_path = out_dir.path().join("out.s");

    let args = CliArgs {
        input: src.to_path_buf(),
        output: Some(asm_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "asm".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "asm emit should succeed, got: {result:?}");

    assert!(asm_path.exists(), "assembly output file should exist");
    let asm = std::fs::read_to_string(&asm_path).unwrap();
    // A trivial `fn main() {}` must lower to at least a `ret` instruction on
    // every supported host backend.
    assert!(
        asm.contains("ret"),
        "assembly output should contain a `ret` instruction; got:\n{asm}"
    );
}

/// `--lto fat` end-to-end (replaces the former T126 error-contract test
/// `test_lto_fat_compiles_to_object`, which pinned the tracked-gap
/// rejection): with `--codegen-units=4` the backend partitions items into
/// CGUs, merges the per-CGU modules in-compiler, optimizes the merged
/// module, and emits an object the `exec` link step turns into a runnable
/// binary. The SRC shape mirrors `thin_lto_e2e.rs`: four leaf functions
/// that must survive partitioning + merging for `main` to compute 10.
#[test]
fn test_lto_fat_multi_cgu_links_and_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("fat.g");
    std::fs::write(
        &src,
        "fn a() -> i32 { 1 }\nfn b() -> i32 { 2 }\nfn c() -> i32 { 3 }\nfn d() -> i32 { 4 }\nfn main() -> i32 { a() + b() + c() + d() }\n",
    )
    .unwrap();
    let out = tmp.path().join("fat_bin");

    let args = CliArgs {
        input: src,
        output: Some(out.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "exec".to_string(),
        linker: None,
        link_flags: None,
        lto: "fat".to_string(),
        codegen_units: Some(4),
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: true,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(
        result.is_ok(),
        "`--lto fat --codegen-units=4 --emit=exec` must succeed, got: {result:?}"
    );
    assert!(out.exists(), "executable not produced by --lto fat");

    let status = std::process::Command::new(&out)
        .status()
        .expect("execute produced binary");
    assert_eq!(
        status.code(),
        Some(10),
        "a()+b()+c()+d() must equal 10 after fat-LTO merge"
    );
}

/// CODEGEN-LLVM-ASM: `--emit=asm` writes host assembly that the
/// system assembler accepts, links with a C harness, and runs.
#[cfg(not(windows))]
#[test]
fn test_emit_asm_round_trip() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let asm_path = out_dir.path().join("out.s");

    let args = CliArgs {
        input: path.to_path_buf(),
        output: Some(asm_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "asm".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "asm emit failed: {result:?}");

    let text = std::fs::read_to_string(&asm_path).expect("asm written");
    assert!(text.contains(".globl"), "asm must export symbols:\n{text}");
    assert!(text.contains("__glyim_fn_"), "asm must name glyim fns");

    // Assemble + link with a C harness calling glyim main (fn_3 here).
    let harness = out_dir.path().join("harness.c");
    std::fs::write(
        &harness,
        "#include <stdio.h>\nint __glyim_fn_3(void);\nint main(void) { int r = __glyim_fn_3(); printf(\"%d\\n\", r); return r != 42; }\n",
    )
    .unwrap();
    let bin = out_dir.path().join("asmbin");
    let obj = out_dir.path().join("out.o");
    // LLVM 23 emits `.prefalign` on x86-64, a directive GNU as rejects: assemble
    // with LLVM's MC assembler when the toolchain ships it, then let `cc` link.
    let mc = std::env::var_os("LLVM_SYS_231_PREFIX")
        .map(|prefix| std::path::PathBuf::from(prefix).join("bin").join("llvm-mc"))
        .filter(|path| path.exists());
    let object = if let Some(mc) = mc {
        let ok = std::process::Command::new(mc)
            .arg("-filetype=obj")
            .arg(&asm_path)
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("spawn llvm-mc");
        assert!(ok.success(), "llvm-mc must assemble the emitted asm");
        obj
    } else {
        asm_path.to_path_buf()
    };
    let cc = std::process::Command::new("cc")
        .arg(&harness)
        .arg(&object)
        .arg("-o")
        .arg(&bin)
        .status()
        .expect("spawn cc");
    assert!(cc.success(), "cc must assemble and link the emitted asm");
    let status = std::process::Command::new(&bin)
        .status()
        .expect("run asm-linked binary");
    assert_eq!(status.code(), Some(0), "asm-linked binary must exit 0 (42)");
}

/// CODEGEN-LLVM-IR: `--emit=llvm-ir` writes ONE merged module
/// (single header; cross-references resolved internally) — the
/// previous per-body concatenation produced invalid IR with repeated
/// `source_filename` headers that clang rejects.
#[test]
fn test_emit_llvm_ir_single_module() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let ir_path = out_dir.path().join("out.ll");

    let args = CliArgs {
        input: path.to_path_buf(),
        output: Some(ir_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "llvm-ir".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "llvm-ir emit failed: {result:?}");

    let text = std::fs::read_to_string(&ir_path).expect("ir written");
    assert_eq!(
        text.matches("source_filename").count(),
        1,
        "IR must be a single merged module:\n{text}"
    );
    assert!(text.contains("define fastcc"), "IR must define glyim fns");
    // aarch64 (Apple and Linux) passes the 8-byte `{ i32, i32 }` aggregate
    // byval; x86-64 SysV passes it in two integer registers.
    #[cfg(target_arch = "aarch64")]
    assert!(
        text.contains("@__glyim_fn_2(ptr byval"),
        "IR must carry the byval composite ABI:\n{text}"
    );
    #[cfg(not(target_arch = "aarch64"))]
    assert!(
        text.contains("@__glyim_fn_2({ i32, i32 }"),
        "IR must pass the composite aggregate by value:\n{text}"
    );

    // Full round-trip where clang is the host compiler (macOS): compile
    // the IR to an object, link with the C harness, run.
    #[cfg(target_os = "macos")]
    {
        let obj_path = out_dir.path().join("out.o");
        let clang = std::process::Command::new("clang")
            .args(["-x", "ir", "-c"])
            .arg(&ir_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("spawn clang");
        assert!(clang.success(), "clang must accept the emitted IR");
        let harness = out_dir.path().join("harness.c");
        std::fs::write(
            &harness,
            "#include <stdio.h>\nint __glyim_fn_3(void);\nint main(void) { int r = __glyim_fn_3(); printf(\"%d\\n\", r); return r != 42; }\n",
        )
        .unwrap();
        let bin = out_dir.path().join("irbin");
        let cc = std::process::Command::new("cc")
            .args([&harness, &obj_path, std::path::Path::new("-o"), &bin])
            .status()
            .expect("spawn cc");
        assert!(cc.success(), "cc must link the IR object");
        let status = std::process::Command::new(&bin)
            .status()
            .expect("run IR-linked binary");
        assert_eq!(status.code(), Some(0), "IR-linked binary must exit 0 (42)");
    }
}

/// CODEGEN-LLVM-CROSS-AARCH64: `--emit=obj --target aarch64-unknown-linux-gnu`
/// produces a real `AArch64` ELF object (`e_machine` = 183) on any host —
/// cross emission needs no host linker support.
#[test]
fn test_emit_obj_cross_aarch64_linux() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let obj_path = out_dir.path().join("cross.o");

    let args = CliArgs {
        input: path.to_path_buf(),
        output: Some(obj_path.clone()),
        opt_level: 0,
        target: Some("aarch64-unknown-linux-gnu".to_string()),
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "cross obj emit failed: {result:?}");

    let bytes = std::fs::read(&obj_path).expect("cross object written");
    assert!(bytes.starts_with(&[0x7f, b'E', b'L', b'F']), "must be ELF");
    assert_eq!(
        u16::from_le_bytes([bytes[18], bytes[19]]),
        183,
        "e_machine must be AArch64 (183)"
    );
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("__glyim_fn_"),
        "cross object must carry mangled glyim symbols"
    );
}

/// CODEGEN-LLVM-DEBUGINFO: `--debug-info` adds DWARF sections to the
/// emitted object (and is mixed into the compile-cache key, so the
/// two configurations never serve each other's objects).
#[test]
fn test_emit_obj_debug_info_sections() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();

    let emit_obj = |debug_info: bool, name: &str| {
        let obj_path = out_dir.path().join(name);
        let args = CliArgs {
            input: path.to_path_buf(),
            output: Some(obj_path.clone()),
            opt_level: 0,
            target: None,
            backend: "llvm".to_string(),
            emit: "obj".to_string(),
            linker: None,
            link_flags: None,
            lto: "off".to_string(),
            codegen_units: None,
            proc_macro_deps: None,
            error_format: "human".to_string(),
            with_stdlib: false,
            allow: Vec::new(),
            warn: Vec::new(),
            deny: Vec::new(),
            time_passes: false,
            self_profile: None,
            explain_rebuild: false,
            opt_bisect_limit: None,
            debug_info,
        };
        let result = run_with_args(args);
        assert!(
            result.is_ok(),
            "obj emit (debug={debug_info}) failed: {result:?}"
        );
        std::fs::read(&obj_path).expect("object written")
    };

    let plain = emit_obj(false, "plain.o");
    let debug = emit_obj(true, "debug.o");
    assert!(
        !plain.windows(10).any(|w| w == b"debug_info"),
        "non-debug object must not carry DWARF sections"
    );
    assert!(
        debug.windows(10).any(|w| w == b"debug_info"),
        "debug object must carry DWARF sections (.debug_info/__debug_info)"
    );
    assert!(
        debug.len() > plain.len(),
        "debug object ({}) must be larger than plain ({})",
        debug.len(),
        plain.len()
    );
}

/// CODEGEN-LLVM-CDYLIB: `--emit=cdylib` on the host triple writes a
/// loadable shared library whose glyim entry point can be `dlopen`ed
/// and called (the proc-macro host contract at the emission level).
/// The fixture program's `main` is `__glyim_fn_3` (add=2, main=3 for
/// this exact source, deterministic numbering).
#[cfg(not(windows))]
#[test]
fn test_emit_cdylib_dlopen_round_trip() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let cdylib_path = out_dir.path().join("out.so");

    let args = CliArgs {
        input: path.to_path_buf(),
        output: Some(cdylib_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "cdylib".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "cdylib emit failed: {result:?}");
    assert!(cdylib_path.exists(), "cdylib output should exist");

    let bytes = std::fs::read(&cdylib_path).expect("cdylib written");
    let is_elf = bytes.starts_with(&[0x7f, b'E', b'L', b'F']);
    let is_mach_o = bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
        || bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xce])
        || bytes.starts_with(&[0xce, 0xfa, 0xed, 0xfe]);
    assert!(is_elf || is_mach_o, "cdylib must carry ELF/Mach-O magic");

    let lib = unsafe { libloading::Library::new(&cdylib_path) }.expect("cdylib must dlopen");
    let main_fn: libloading::Symbol<unsafe extern "C" fn() -> i32> =
        unsafe { lib.get(b"__glyim_fn_3") }.expect("main symbol must resolve");
    let rc = unsafe { main_fn() };
    assert_eq!(rc, 42, "dlopened glyim main must compute 20 + 22");
}

/// PM-CDylib witness: a proc-macro crate authored in glyim itself compiles
/// (`--emit=cdylib`) to a shared library that `glyim_proc_macro::load_cdylib`
/// can dlopen — i.e. the emitted artifact carries the exact
/// `glyim_proc_macro_main` C-ABI symbol (not just the mangled
/// `__glyim_fn_N`), the glyim-authored entry registers one macro `mk`, and
/// expanding `mk` through the host registry yields the fixed output token
/// `42` the `.g` expand fn writes.
///
/// Spike notes recorded while landing this witness (all verified against the
/// real compiler, not assumed):
/// - `.g` can express the host ABI: `extern "C" fn` pointer types, raw
///   `*mut`/`*const` params, local `extern "C" { fn malloc }` declarations,
///   and string-literal `as_ptr()` for the macro name / token text.
/// - Both the expand fn and the entry fn must be plain (non-`extern "C"`)
///   glyim `fn`s; the C ABI is provided by the backend wrapper, exactly like
///   entry `main`. Two verified reasons: (1) naming an `extern "C"` fn as a
///   value lowers to the undecorated extern symbol (`_mk_expand`), which the
///   mangled definition never satisfies, so the cdylib link fails undefined;
///   (2) typeck registers every `extern "C"` fn in `extern_fns` regardless
///   of body presence, and mono then skips it as a bodyless extern — an
///   `extern "C"` entry fn alongside any plain helper fn silently drops out
///   of the emitted object (only the empty-mono fallback saves a crate
///   whose *only* fn is the extern entry). Calling-convention caveat: the
///   plain expand fn is `fastcc` while the host calls it as C-ABI; for this
///   void, pointer-args-only signature the argument registers agree on the
///   supported targets, but a fully C-convention expand entry would need
///   the extern-fn handling above fixed (tracked as a remaining gap).
/// - Struct layout: `PmStr`/`PmToken`/`PmTokenStream` are declared in ABI
///   field order and glyim's layout follows declaration order, matching the
///   host's `#[repr(C)]` layout (verified by the expansion below reading the
///   token text back through the host's `pm_to_tokens`).
/// - The output token buffer is allocated with libc `malloc` (resolved from
///   the host process at dlopen); the host frees it with `pm_ts_free`, whose
///   system-allocator dealloc pairs with `malloc` in-process.
#[cfg(not(windows))]
#[test]
fn test_glyim_emitted_proc_macro_cdylib_loads_and_expands() {
    const DEP_SRC: &str = r#"struct PmStr {
    ptr: *const u8,
    len: u32,
}

struct PmToken {
    kind: u16,
    text: PmStr,
}

struct PmTokenStream {
    ptr: *mut PmToken,
    len: u32,
    cap: u32,
}

type PmMacroFn = extern "C" fn(*mut PmTokenStream, *mut PmTokenStream);
type PmRegisterFn = extern "C" fn(*mut u8, *const u8, PmMacroFn);

fn mk_expand(_input: *mut PmTokenStream, output: *mut PmTokenStream) -> () {
    extern "C" {
        fn malloc(size: usize) -> *mut u8;
    }
    unsafe {
        let buf = malloc(24) as *mut PmToken;
        let text = "42";
        (*buf).kind = 50;
        (*buf).text.ptr = text.as_ptr();
        (*buf).text.len = 2;
        (*output).ptr = buf;
        (*output).len = 1;
        (*output).cap = 1;
    }
}

#[no_mangle]
pub fn glyim_proc_macro_main(reg: *mut u8, cb: PmRegisterFn) -> () {
    let name = "mk";
    unsafe {
        cb(reg, name.as_ptr(), mk_expand);
    }
}
"#;
    let mut tmp = NamedTempFile::new().unwrap();
    write!(tmp, "{DEP_SRC}").unwrap();
    let dep_path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let cdylib_path = out_dir.path().join("dep.so");

    let args = CliArgs {
        input: dep_path.to_path_buf(),
        output: Some(cdylib_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "cdylib".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(
        result.is_ok(),
        "glyim-authored proc-macro cdylib emit failed: {result:?}"
    );
    assert!(cdylib_path.exists(), "cdylib output should exist");

    // The exact host entry symbol must be present in the artifact's string
    // table (the mangled body alone — `__glyim_fn_N` — is what load_cdylib
    // rejected before this work).
    let bytes = std::fs::read(&cdylib_path).expect("cdylib written");
    assert!(
        bytes
            .windows(b"glyim_proc_macro_main".len())
            .any(|w| w == b"glyim_proc_macro_main"),
        "cdylib must contain the exact `glyim_proc_macro_main` symbol"
    );

    // Load through the real host loader: resolves the symbol, calls it with
    // the register callback, and collects the registered macro.
    let loaded = glyim_proc_macro::load_cdylib(cdylib_path.to_str().unwrap())
        .expect("load_cdylib must succeed on the glyim-emitted cdylib");
    assert!(
        loaded.registry.contains("mk"),
        "loaded registry must contain the `mk` macro registered from .g"
    );
    // Empty input: `mk_expand` ignores its input and always emits `42`.
    // (`&[]` keeps this test free of a direct `glyim-syntax` dependency;
    // the token type is inferred from `expand`'s signature.)
    let out = loaded
        .registry
        .expand("mk", &[])
        .expect("mk must be registered");
    assert_eq!(out.len(), 1, "mk must emit exactly one token, got {out:?}");
    assert_eq!(out[0].1, "42", "mk must emit the fixed token `42`");

    // End-to-end through the two-stage build: compiling an unrelated user
    // program with `--proc-macro-deps <dep.g>` recursively compiles the dep
    // to a cdylib, dlopens it, retains the LoadedCrate for the registry's
    // lifetime, and compiles the user program. (No macro invocation in the
    // user program: this asserts the build/load/retain path, while the
    // expansion assertion above covers the ABI round trip.)
    let mut user = NamedTempFile::new().unwrap();
    writeln!(user, "fn main() {{}}").unwrap();
    let user_path = user.into_temp_path();
    let user_obj = out_dir.path().join("user.o");
    let args = CliArgs {
        input: user_path.to_path_buf(),
        output: Some(user_obj),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: Some(dep_path.to_string_lossy().into_owned()),
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(
        result.is_ok(),
        "compile with glyim-authored proc-macro dep failed: {result:?}"
    );
}

/// CODEGEN-LLVM-OBJ: `--emit=obj` writes a real host object file
/// (Mach-O/ELF magic) carrying the mangled glyim function symbols for
/// a program exercising composite ABI shapes (struct by value).
#[test]
fn test_emit_obj_writes_host_object_with_symbols() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "struct Pair {{ a: i32, b: i32 }}\nfn add(p: Pair) -> i32 {{ p.a + p.b }}\nfn main() -> i32 {{ add(Pair {{ a: 20, b: 22 }}) }}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let out_dir = tempfile::tempdir().unwrap();
    let obj_path = out_dir.path().join("out.o");

    let args = CliArgs {
        input: path.to_path_buf(),
        output: Some(obj_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "obj emission failed: {result:?}");

    let bytes = std::fs::read(&obj_path).expect("object file written");
    assert!(!bytes.is_empty(), "object file must be non-empty");
    let is_elf = bytes.starts_with(&[0x7f, b'E', b'L', b'F']);
    let is_mach_o = bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
        || bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xce])
        || bytes.starts_with(&[0xce, 0xfa, 0xed, 0xfe]);
    assert!(is_elf || is_mach_o, "object must carry ELF/Mach-O magic");
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("__glyim_fn_"),
        "object string table must contain mangled glyim symbols"
    );
}

/// `--lto thin` used to be a tracked gap; it now runs `llvm-lto2` (with
/// the `-r=` symbol-resolution directives it requires). When `llvm-lto2`
/// is unavailable the compile must fail with an actionable diagnostic
/// naming the missing tool (degraded-path contract).
#[test]
fn test_lto_thin_is_no_longer_a_tracked_gap() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();

    let args = CliArgs {
        input: path.to_path_buf(),
        output: None,
        opt_level: 2,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "thin".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    // Two acceptable outcomes: success when llvm-lto2 is present, or a
    // diagnostic naming the missing tool. What is NOT acceptable is
    // succeeding silently as a no-op or emitting an unrelated error.
    if let Err(diags) = result {
        let joined = diags
            .iter()
            .map(|d| format!("{d:?}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("llvm-lto2"),
            "LTO=thin failure must name llvm-lto2; got:\n{joined}"
        );
    }
}

/// Phase 9.2: `--emit=cdylib` compiles the program to an object then links it
/// into a position-independent shared library (`-shared`). This is the host
/// artifact a proc-macro crate compiles to so `load_cdylib` can dlopen it
/// during macro expansion. We assert the shared object is produced.
///
/// Gated to Linux: glyim's default target triple is `x86_64-unknown-linux-gnu`
/// (it emits ELF objects), and the host `cc`/`ld` on Linux links ELF cleanly.
/// On macOS the host linker expects Mach-O, so it cannot link the default ELF
/// object — that host/target mismatch is a separate cross-compilation concern,
/// not a cdylib-emit defect.
#[cfg(target_os = "linux")]
#[test]
fn test_emit_cdylib_produces_shared_library() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let src = tmp.into_temp_path();

    let out_dir = tempfile::tempdir().unwrap();
    let cdylib_path = out_dir.path().join("out.so");

    let args = CliArgs {
        input: src.to_path_buf(),
        output: Some(cdylib_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "cdylib".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(
        result.is_ok(),
        "cdylib emit should succeed, got: {result:?}"
    );
    assert!(cdylib_path.exists(), "cdylib output should exist");
    let meta = std::fs::metadata(&cdylib_path).unwrap();
    assert!(meta.len() > 0, "cdylib output should be non-empty");
}
#[test]
fn test_lto_invalid_value_rejected() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();

    let args = CliArgs {
        input: path.to_path_buf(),
        output: None,
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "bogus".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_err(), "invalid --lto value must be rejected");
}

/// Phase: native executable (`--emit=exec`). On a darwin host the produced
/// binary must link and *run* (exit 0), which proves the codegen emitted a
/// C-ABI `main` entry symbol that forwards into the glyim `main` body. We
/// target `x86_64-apple-darwin` so the test is reproducible on the macOS host
/// (the default ELF triple needs a Linux linker, covered by the Linux CI
/// matrix).
///
/// Note: a richer body such as `let _x = 2 + 3;` cannot be used here because
/// `i32` integer-literal arithmetic type-checking is a *separate, pre-existing*
/// gap (it lowers to `TyKind::Error` and fails codegen) — that is unrelated to
/// native-exec output and is tracked outside this phase.
#[cfg(target_os = "macos")]
#[test]
fn exec_emit_links_and_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("run.g");
    std::fs::write(&src, "fn main() {}\n").unwrap();
    let out = tmp.path().join("run_bin");

    let args = CliArgs {
        input: src.clone(),
        output: Some(out.clone()),
        opt_level: 0,
        target: Some("x86_64-apple-darwin".to_string()),
        backend: "llvm".to_string(),
        emit: "exec".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "glyim-cli --emit=exec failed: {result:?}");
    assert!(out.exists(), "executable not produced");

    // The binary must actually run to completion with a zero exit code.
    let status = std::process::Command::new(&out)
        .status()
        .expect("execute produced binary");
    assert!(status.success(), "produced binary exited non-zero");
}

/// CODEGEN-LLVM-EXEC: a host-target executable exercising runtime
/// allocation linkage (`String` growth through realloc) links and
/// runs with the computed exit code.
#[test]
fn exec_emit_host_string_growth_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("grow.g");
    std::fs::write(
        &src,
        "fn main() -> i32 {\n    let mut s = String::new();\n    let mut i = 0;\n    while i < 50 { s.push_str(\"a\"); i = i + 1; }\n    s.len() as i32\n}\n",
    )
    .unwrap();
    let out = tmp.path().join("grow_bin");

    let args = CliArgs {
        input: src.clone(),
        output: Some(out.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "exec".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: true,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "glyim-cli --emit=exec failed: {result:?}");
    assert!(out.exists(), "executable not produced");

    let status = std::process::Command::new(&out)
        .status()
        .expect("execute produced binary");
    assert_eq!(status.code(), Some(50), "grown string length must be 50");
}

// ---------------------------------------------------------------------------
// M2.1: phase instrumentation flags (`--time-passes`, `--self-profile`,
// `--emit=stats`). The parse-level tests pin the clap wiring — especially
// that the optional `--self-profile` value can never swallow the
// positional INPUT — and the `--emit=stats` run-level test pins the
// on-disk report contract.
// ---------------------------------------------------------------------------

/// `--emit=stats` is a recognised emit kind.
#[test]
fn test_emit_stats_flag_parses() {
    let args = CliArgs::try_parse_from(["glyim", "--emit", "stats", "input.g"]).unwrap();
    assert_eq!(args.emit, "stats");
}

/// `--time-passes` is a plain boolean flag: it must never consume the
/// positional INPUT that follows it.
#[test]
fn test_time_passes_flag_does_not_swallow_input() {
    let args = CliArgs::try_parse_from(["glyim", "--time-passes", "input.g"]).unwrap();
    assert!(args.time_passes);
    assert_eq!(args.input, std::path::PathBuf::from("input.g"));
}

/// A bare `--self-profile` defaults to `./trace.json`, and the positional
/// INPUT stays the positional INPUT (the value is `=`-bound).
#[test]
fn test_self_profile_default_value() {
    let args = CliArgs::try_parse_from(["glyim", "--self-profile", "input.g"]).unwrap();
    assert_eq!(
        args.self_profile,
        Some(std::path::PathBuf::from("trace.json"))
    );
    assert_eq!(args.input, std::path::PathBuf::from("input.g"));
}

/// `--self-profile=FILE` binds the explicit path.
#[test]
fn test_self_profile_explicit_value() {
    let args = CliArgs::try_parse_from(["glyim", "--self-profile=out.json", "input.g"]).unwrap();
    assert_eq!(
        args.self_profile,
        Some(std::path::PathBuf::from("out.json"))
    );
}

/// Run-level contract: `--emit=stats` writes a schema-versioned JSON
/// report with the phase list and counters, and no object file is needed.
#[test]
fn test_emit_stats_writes_report() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let src = tmp.into_temp_path();

    let out_dir = tempfile::tempdir().unwrap();
    let stats_path = out_dir.path().join("out.stats.json");

    let args = CliArgs {
        input: src.to_path_buf(),
        output: Some(stats_path.clone()),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "stats".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "--emit=stats failed: {result:?}");
    assert!(stats_path.exists(), "stats report not written");

    let text = std::fs::read_to_string(&stats_path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).expect("report is valid JSON");
    assert_eq!(value["version"], 1, "schema version pinned at 1");
    let phases = value["phases"].as_array().expect("phases array");
    assert!(!phases.is_empty(), "phase rows present");
    assert!(value["total_micros"].is_u64(), "total_micros present");
    assert!(value["mono_bodies"].is_u64(), "mono_bodies present");
    assert!(value["warnings"].is_u64(), "warnings present");
}

/// Run-level contract: `--time-passes` + `--self-profile` on a normal
/// object compile — the trace file is written and the compile succeeds.
#[test]
fn test_self_profile_writes_trace_file() {
    // The compile cache is content-addressed and persists across runs
    // ($HOME/.glyip/cache/glyim); a cache hit skips the pipeline and
    // records no profile. Bust it with a process-unique comment so this
    // test always exercises a real compile.
    let token = std::process::id();
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "// cache-buster: self-profile-trace-{token}\nfn main() {{}}"
    )
    .unwrap();
    let src = tmp.into_temp_path();

    let out_dir = tempfile::tempdir().unwrap();
    let trace_path = out_dir.path().join("trace.json");
    let obj_path = out_dir.path().join("out.o");

    let args = CliArgs {
        input: src.to_path_buf(),
        output: Some(obj_path),
        opt_level: 0,
        target: None,
        backend: "llvm".to_string(),
        emit: "obj".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib: false,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: true,
        self_profile: Some(trace_path.clone()),
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    };
    let result = run_with_args(args);
    assert!(result.is_ok(), "profiled compile failed: {result:?}");
    let text = std::fs::read_to_string(&trace_path).expect("trace file written");
    let value: serde_json::Value = serde_json::from_str(&text).expect("trace is valid JSON");
    let events = value["traceEvents"].as_array().expect("traceEvents array");
    assert!(
        events
            .iter()
            .any(|e| e["ph"] == "X" && e["name"] == "codegen"),
        "object compiles record the codegen phase"
    );
}

// ---- `--emit=run` (M2.4: in-process interpreter execution) ----

/// Helper: build `CliArgs` for `--emit=run` over a temp source file.
fn run_args(src_path: &std::path::Path, backend: &str, with_stdlib: bool) -> CliArgs {
    CliArgs {
        input: src_path.to_path_buf(),
        output: None,
        opt_level: 0,
        target: None,
        backend: backend.to_string(),
        emit: "run".to_string(),
        linker: None,
        link_flags: None,
        lto: "off".to_string(),
        codegen_units: None,
        proc_macro_deps: None,
        error_format: "human".to_string(),
        with_stdlib,
        allow: Vec::new(),
        warn: Vec::new(),
        deny: Vec::new(),
        time_passes: false,
        self_profile: None,
        explain_rebuild: false,
        opt_bisect_limit: None,
        debug_info: false,
    }
}

/// M2.4: `--emit=run` executes the program in-process and surfaces the
/// program's (masked) return value as the process exit code — the same
/// contract a linked `--emit=exec` binary has for the OS.
#[test]
fn test_emit_run_returns_program_exit_code() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() -> i32 {{\n    3\n}}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", false));
    assert!(result.is_ok(), "run mode must succeed: {result:?}");
    assert_eq!(result.unwrap(), 3, "program exit code must propagate");
}

/// M2.4: exit-code masking matches a real process (`300 & 0xff == 44`),
/// and `--with-stdlib` injection composes with run mode.
#[test]
fn test_emit_run_masks_exit_code_like_a_native_binary() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() -> i32 {{\n    300\n}}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", true));
    assert!(result.is_ok(), "run mode must succeed: {result:?}");
    assert_eq!(result.unwrap(), 44, "exit code must be masked to 0xff");
}

/// M2.4: a unit-returning `main` exits 0 (the println smoke path — the
/// interpreter's FFI stdout buffer flows to the process stdout).
#[test]
fn test_emit_run_unit_main_with_stdlib_exits_zero() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "fn main() {{\n    println!(\"hello from run mode\");\n}}"
    )
    .unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", true));
    assert!(result.is_ok(), "run mode must succeed: {result:?}");
    assert_eq!(result.unwrap(), 0, "a unit-returning main exits 0");
}

/// M2.4: a program that panics (division by zero — the run-fail corpus
/// shape) exits 101, matching `glyim_panic` and a native `--emit=exec`
/// binary; stderr carries the canonical panic line.
#[test]
fn test_emit_run_panicking_program_exits_101() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() -> i32 {{\n    let z = 0;\n    5 / z\n}}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", false));
    assert!(
        result.is_ok(),
        "a panicking program is a successful driver run: {result:?}"
    );
    assert_eq!(result.unwrap(), 101, "panics exit 101 like the native path");
}

/// M5.11: `--opt-bisect-limit` threads from the CLI through the pipeline
/// into `optimize_with_bisect` and is behaviour-preserving on a valid
/// program — the bisected `--emit=run` produces the same (masked) exit code
/// as the un-bisected one, because the passes the limit skips
/// (`constant_prop`, `dce`, …) are semantics-preserving.
#[test]
fn test_emit_run_opt_bisect_limit_preserves_program_behavior() {
    let src = "fn main() -> i32 {\n    let dead: i32 = 40 + 2;\n    3\n}\n";
    let mut tmp = NamedTempFile::new().unwrap();
    write!(tmp, "{src}").unwrap();
    let path = tmp.into_temp_path();

    let mut full = run_args(&path, "llvm", false);
    full.opt_level = 2;
    let full_code = run_with_args(full).expect("un-bisected run must succeed");

    let mut bisected = run_args(&path, "llvm", false);
    bisected.opt_level = 2;
    bisected.opt_bisect_limit = Some(2);
    let bisected_code =
        run_with_args(bisected).expect("bisected run (--opt-bisect-limit=2) must succeed");

    assert_eq!(
        full_code, bisected_code,
        "the bisect limit must not change a valid program's behaviour"
    );
}

/// M2.4: a compile error in run mode is a driver failure (diagnostics
/// path), not a program exit code.
#[test]
fn test_emit_run_compile_error_is_driver_failure() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() -> i32 {{").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", false));
    assert!(result.is_err(), "compile errors must fail the driver");
}

/// M2.4: `--backend=bytecode` with `--emit=run` is an explicit error —
/// the bytecode backend is a codegen backend; run mode executes through
/// the interpreter. Silent ignore would violate the driver's honesty rule.
#[test]
fn test_emit_run_rejects_bytecode_backend() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "bytecode", false));
    assert!(result.is_err(), "bytecode + run must be rejected");
    let err_text = format!("{:?}", result.unwrap_err());
    assert!(
        err_text.contains("--emit=run") || err_text.contains("--backend"),
        "error must name the conflicting flags; got: {err_text}"
    );
}

/// M2.4: `--backend=interp` is only valid together with `--emit=run`;
/// it does not emit code, so every other emit kind is an explicit error.
#[test]
fn test_backend_interp_rejects_codegen_emit_kinds() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();
    let mut args = run_args(&path, "interp", false);
    args.emit = "obj".to_string();
    let result = run_with_args(args);
    assert!(result.is_err(), "interp backend cannot emit code");
    let err_text = format!("{:?}", result.unwrap_err());
    assert!(
        err_text.contains("--emit=run"),
        "error must point at the run emit kind; got: {err_text}"
    );
}

/// M2.4: `--backend=interp --emit=run` is the explicit spelling of the
/// interpreter run path and behaves like the default spelling.
#[test]
fn test_backend_interp_with_run_mode_executes() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() -> i32 {{\n    7\n}}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "interp", false));
    assert!(result.is_ok(), "interp run mode must succeed: {result:?}");
    assert_eq!(result.unwrap(), 7);
}

/// M2.4: `--output` writes no artifact in run mode (execution happens
/// in-process), so the flag is rejected instead of silently ignored.
#[test]
fn test_emit_run_rejects_output_flag() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn main() {{}}").unwrap();
    let path = tmp.into_temp_path();
    let mut args = run_args(&path, "llvm", false);
    args.output = Some(std::path::PathBuf::from("unused.o"));
    let result = run_with_args(args);
    assert!(result.is_err(), "--output with --emit=run must be rejected");
    let err_text = format!("{:?}", result.unwrap_err());
    assert!(
        err_text.contains("--output"),
        "error must name the inapplicable flag; got: {err_text}"
    );
}

/// M2.4: a program without `main` is a clean, actionable error in run
/// mode (unlike the fixture fallback the test harness keeps).
#[test]
fn test_emit_run_missing_main_is_actionable_error() {
    let mut tmp = NamedTempFile::new().unwrap();
    writeln!(tmp, "fn helper() -> i32 {{ 1 }}").unwrap();
    let path = tmp.into_temp_path();
    let result = run_with_args(run_args(&path, "llvm", false));
    assert!(result.is_err(), "no-main program must be a driver error");
    let err_text = format!("{:?}", result.unwrap_err());
    assert!(
        err_text.contains("main"),
        "error must say main was not found; got: {err_text}"
    );
}
