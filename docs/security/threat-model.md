# Glyim threat model

Status: **living document**, reviewed 2026-12-28 (master plan M12.5).
Scope: the Glyim compiler and its tooling as **parsers of untrusted input** —
the `glyim` CLI, `glyim-lsp`, `glyip`, macro expansion, and the binary module
image decoder. Runtime soundness of compiled programs is covered only at the
boundary where the compiler itself decides what code to emit (silent
miscompile is an asset); the generated program's own input handling is the
program author's threat model.

Companion document: [`SECURITY.md`](../../SECURITY.md) is the reporting
policy. This document is the design-level model and the audit record for the
current tree.

## 1. Assets

| Asset | Why it matters | Primary owner |
|---|---|---|
| **Compiler correctness** | A silent miscompile (elided bounds check, missed drop, wrong ABI) is a security bug in every compiled program. | frontend, typeck, lower, mir, codegen |
| **Host filesystem** | The compiler reads source and include files; reading outside the project leaks files into diagnostics, dependencies, or the output binary. | vfs, pipeline, meta |
| **Host process integrity** | The compiler is a long-lived process in an editor (LSP) and parses hostile source; memory unsafety, OOM, stack overflow, or panics are denial of service and, with `unsafe`, worse. | every crate in the front end |
| **Host environment** | `env!` / `option_env!` read compile-time environment variables into generated code. | meta |
| **Network / registry** | `glyip` downloads dependency metadata and tarballs from a registry; a hostile registry or MITM can supply malicious source. | glyip |
| **Supply chain** | The crate graph, Git dependencies, build scripts, and proc-macro crates run with the user's privileges. | Cargo, `deny.toml`, `supply-chain/`, release |
| **Editor session** | An LSP client can send arbitrary JSON-RPC requests; the server reads files from URIs the client names. | glyim-lsp |

## 2. Trust boundaries

1. **Source text → compiler.** The `.g` file, any `include!`/`include_str!`/
   `include_bytes!` target, and any `mod foo;` module file are untrusted.
   This is the main boundary contested by the master plan's M12.5.
2. **Compiler → host filesystem.** The compiler is allowed to read the
   project source tree; it must not escape that tree through `include!`, module
   resolution, or dependency extraction.
3. **Registry ↔ compiler.** Index JSON and `.crate` tarballs cross a network
   boundary. SHA-256 checksums protect integrity against a tampered tarball but
   are only as trustworthy as the metadata that carries them (see §6).
4. **Proc-macro dylib ↔ compiler.** A proc-macro cdylib is loaded with
   `dlopen` and runs in-process. This is an explicit **opt-in** trust
   boundary: `--proc-macro-deps` means "I trust this native code as much as the
   compiler itself".
5. **Editor ↔ LSP server.** The LSP client is the user's editor. A hostile
   workspace can make the server read files that the *client* names, but the
   process runs as the same user; this is not a privilege boundary (matches
   rust-analyzer's model).
6. **Serialized bytes → VM.** A `glyim.module-image/1` file is untrusted
   binary input decoded by `glyim-bytecode-vm::decode_module`.

## 3. Attacker profiles

| Profile | Capability | Target | In scope? |
|---|---|---|---|
| **A. Untrusted `.g` source** | Fully controls one source file, its macros, includes, and module layout. Cannot run code at compile time (except through an enabled proc macro). | Compiler crash / stack overflow / OOM / arbitrary file read at compile time / silent miscompile. | Yes |
| **B. Malicious proc-macro crate** | Native code (`cdylib`) loaded into the compiler process; can do anything the compiler process can. | Everything; no privilege boundary exists. | Yes, but accepted only as opt-in |
| **C. Malicious dependency crate** | Controls Glyim source of a dependency crate (registry or path/git). | Compiler memory safety, generated binary behaviour, data flowing through the dependency. | Yes |
| **D. Malicious registry metadata / tarball** | Controls index JSON, versions, checksums, tarball bytes. | Code execution at build time via extracted sources; disk/memory exhaustion; path traversal out of the cache. | Yes |
| **E. Malicious LSP request** | Controls JSON-RPC frames and URIs sent to `glyim-lsp`. | Crash, memory exhaustion, reading files the user did not open. | Same-user DoS only; not a privilege boundary |
| **F. Malicious `GLYIM_META` bytes / module image** | Controls a bytecode module-image file. | VM memory exhaustion, host crash, executing unintended bytecode. | Yes |

> **Note on `GLYIM_META`.** As of this audit there is no `GLYIM_META`
> environment variable, side-channel file, or standalone metadata container in
> the tree (verified with `rg`). The only serialized metadata/bytecode format
> the compiler decodes is the bytecode **module image**
> (`glyim.module-image/1`) in `crates/glyim-bytecode-vm/src/image.rs`.
> Likewise, `crates/glyim-meta` contains no binary metadata decoder and no
> production `unsafe`; its only input is the macro token stream derived from
> the CST (audited in §4.2).

## 4. Surface catalogue

Every surface names its current limit or mitigation and the file:line where it
lives. "None" is stated explicitly where a limit is absent.

### 4.1 Source reader, encoding, and offsets

| Control | Current state | Location |
|---|---|---|
| UTF-8 only | `read_to_string` / `String` everywhere; invalid UTF-8 is a read error, never lossy-decoded. | `crates/glyim-vfs/src/lib.rs:121` |
| Source byte-offset ceiling | `MAX_SOURCE_LEN = u32::MAX` (4 GiB); `Vfs::add_file_from_disk` / `add_file_content` / `set_file_content` refuse anything larger before it enters the compiler, so no `u32` span offset can wrap. | `crates/glyim-span/src/lib.rs:176`, `crates/glyim-vfs/src/lib.rs:87` |
| Duplicate-path overwrite | `add_file_content` overwrites the registered content for an existing path. | `crates/glyim-vfs/src/lib.rs:140` |
| CLI source read | `inject_assembled_stdlib` reads the file with `read_to_string`, prepends stdlib, then registers through the VFS gate; the combined string is checked by `add_file_content`. | `crates/glyim-cli/src/lib.rs:138` |
| `--emit=syntax` path | Reads source directly with `read_to_string` and parses without the VFS gate; there is **no explicit file-size cap** here beyond OS memory. The parser's depth limits still apply. | `crates/glyim-pipeline/src/lib.rs:946` |
| Lexer | Single forward pass over UTF-8 chars; identifiers/numbers/strings/comments are iterative (block-comment nesting is an iterative `u32` counter). No recursion. | `crates/glyim-frontend/src/lexer.rs:104`, `:463`, `:528` |

### 4.2 Frontend: lexer / parser

| Control | Current state | Location |
|---|---|---|
| Expression nesting depth | `MAX_EXPR_DEPTH = 256`; deep chains emit a diagnostic and consume one token for progress instead of recursing. | `crates/glyim-frontend/src/parser/mod.rs:57`, `crates/glyim-frontend/src/parser/expr.rs:30` |
| Block nesting depth | Shares `recursion_depth` (256). | `crates/glyim-frontend/src/parser/expr.rs:6` |
| Type and pattern nesting depth | Guarded by the same 256 budget. | `crates/glyim-frontend/src/parser/ty.rs:6`, `crates/glyim-frontend/src/parser/pat.rs:6` |
| GSX element nesting | Independent `MAX_GSX_DEPTH = 128`. | `crates/glyim-frontend/src/parser/gsx.rs:19`, `:32` |
| Token-tree nesting | `parse_token_tree` uses `recursion_depth`, so macro argument trees are bounded by 256. | `crates/glyim-frontend/src/parser/item.rs:428` |
| Item nesting (`mod a { mod b { … } }`) | **Was unguarded** (stack-overflow vector); now bounded by `MAX_EXPR_DEPTH` in a wrapper that keeps the depth counter balanced across early returns. | `crates/glyim-frontend/src/parser/item.rs:6` |
| Use-tree nesting (`use a::{b::{…}}`) | **Was unguarded**; now bounded the same way. | `crates/glyim-frontend/src/parser/item.rs:1091` |
| Wildcard/unsafe code | Frontend has no production `unsafe`; ratchet lints enforce no `unwrap`/`expect`/`panic` in parser paths (tests use them). | `crates/glyim-frontend/src/lib.rs` lints |
| Other decoders in this crate | None — parser consumes tokens only. | — |

### 4.3 Module loader (`mod foo;`)

| Control | Current state | Location |
|---|---|---|
| Path policy | The target name is the parsed `Ident`; the loader only tries `dir/<name>.g` and `dir/<name>/mod.g`, so `..`/absolute paths from source cannot select a target. | `crates/glyim-pipeline/src/mod_loader.rs:56`, `:82` |
| Cycle detection | Canonical paths currently on the expansion stack are tracked; a repeat emits a diagnostic and leaves the module unexpanded. | `crates/glyim-pipeline/src/mod_loader.rs:79`, `:122` |
| Recursion depth | No dedicated numeric cap; bounded by the filesystem tree depth and the cycle guard. | `crates/glyim-pipeline/src/mod_loader.rs:82` |
| File-size cap | None on the per-module `read_to_string`; the flattened crate is re-registered through the VFS gate after flattening, which caps the result at `MAX_SOURCE_LEN`. | `crates/glyim-pipeline/src/mod_loader.rs:133` |

### 4.4 Macro expansion and `include!` path policy (`glyim-meta`)

| Control | Current state | Location |
|---|---|---|
| Macro recursion depth | Default limit 128 (`RECURSION_LIMIT`, `depth > limit` emits a diagnostic). | `crates/glyim-meta/src/expander/mod.rs:36`, `:456` |
| Total expansion work | **Was absent** (a macro expanding to two copies of itself grows exponentially in *breadth*); now a budget of 100 000 expansions per crate, with a "macro expansion budget exceeded" diagnostic. | `crates/glyim-meta/src/expander/mod.rs:28`, `:478` |
| `include!` / `include_str!` / `include_bytes!` path policy | **Was absent**: absolute paths and `../` escapes were read from disk. Now, when the calling source path is known (the compiler pipeline always sets the VFS), relative paths resolve against the including file's directory and the canonical target must stay inside that directory; absolute paths and `..` escapes are rejected. Without a caller path (library tests with `FileId::BOGUS`) the legacy path is used. | `crates/glyim-meta/src/expander/mod.rs:712`, `:740` |
| Include size cap | **Was absent**; now 64 MiB per included target, checked before reading. | `crates/glyim-meta/src/expander/mod.rs:32`, `:744` |
| Malformed string-literal tokens | **Was a panic**: `[1..len-1]` sliced unterminated `"` tokens (length 1). Now a quote-stripping helper returns the empty string for a non-delimited token. | `crates/glyim-meta/src/expander/mod.rs:1787` (`strip_string_quotes`) |
| Existence of `unsafe` | None in production `glyim-meta` code (only tests use `unsafe` to mutate env vars). | crate grep |
| Binary metadata decoder | None in `glyim-meta`; input is the CST token stream. | — |
| `env!` / `option_env!` | Read arbitrary process environment variables at compile time; the value is embedded in the generated literal. **No allowlist.** Untrusted source should be compiled in a scrubbed environment. | `crates/glyim-meta/src/expander/mod.rs` (`BuiltinMacro::Env`) |
| `file!` | Leaks the source path (host path) into the program, by design. | `crates/glyim-meta/src/expander/mod.rs` (`BuiltinMacro::File`) |

### 4.5 Proc-macro sandbox (`glyim-proc-macro`)

| Control | Current state | Location |
|---|---|---|
| Isolation model | **No sandbox.** A proc-macro is a native `cdylib` loaded with `dlopen`/`LoadLibraryW` and executed in the compiler process. Users must pass `--proc-macro-deps` explicitly to load one. | `crates/glyim-proc-macro/src/lib.rs:332`, `crates/glyim-cli/src/lib.rs:67`, `:1631` |
| ABI boundary | `#[repr(C)]` token stream (`PmStr`, `PmToken`, `PmTokenStream`); strings are copied across the boundary with `from_utf8_lossy`; the host rejects output tokens whose kind falls outside the compiler's token-kind space. | `crates/glyim-proc-macro/src/lib.rs:60`, `:204`, `crates/glyim-meta/src/expander/mod.rs:537` |
| Raw-pointer validation | Pointers/lengths/capacities in a `PmTokenStream` are trusted (the dylib is arbitrary code anyway). A buggy dylib returning an inconsistent `len`/`cap` can read out of bounds. The boundary is not a safety boundary. | `crates/glyim-proc-macro/src/lib.rs:135`, `:167`, `:204` |
| Supply-chain angle | Proc macros execute arbitrary native code; treat the dependency exactly like a build script. Enabling one is the user's trust decision. | `SECURITY.md` §Scope |

### 4.6 LSP request decoding (`glyim-lsp`)

| Control | Current state | Location |
|---|---|---|
| JSON-RPC framing and `Content-Length` decoding | Delegated to the external `async-lsp` crate (`run_buffered`); there is **no application-level maximum frame/body size**. | `crates/glyim-lsp/src/server.rs:55` |
| Backpressure | The analysis queue is a bounded `tokio::mpsc::channel(16)`; `try_send` drops edits with a warning instead of growing without bound. | `crates/glyim-lsp/src/server.rs:40` |
| Document content | `didOpen` / `didChange` carry full text; the analysis driver registers it in the VFS, where `MAX_SOURCE_LEN` applies. | `crates/glyim-lsp/src/handler.rs:977`, `:998` |
| URI → path | `path_from_uri` parses with `url::Url`; non-`file:` URIs fall back to the raw path string. The client is trusted (same user). | `crates/glyim-lsp/src/handler.rs:1207` |
| Watched-file reads | `std::fs::read_to_string` on paths the client named; unreadable files are logged and skipped. | `crates/glyim-lsp/src/handler.rs:1045` |
| Request payload JSON | `serde_json` is used for typed request parameters and `CodeLens.data`; deserialization errors are surfaced, not panicked. | `crates/glyim-lsp/src/execute_command.rs:183` |

### 4.7 Bytecode module image (`glyim-bytecode-vm`)

| Control | Current state | Location |
|---|---|---|
| Structural validation | Magic, version range (1..=2), header size, entry index, block-offset range, UTF-8 string pool, and trailing bytes are checked; every failure is an `ImageError`. | `crates/glyim-bytecode-vm/src/image.rs:328` |
| Bounds-checked reads | `Reader::take` is the only cursor; short reads return `Truncated` with needed/available counts; `saturating_add` prevents overflow. | `crates/glyim-bytecode-vm/src/image.rs:266` |
| Untrusted count allocation | **Was unbounded**: `Vec::with_capacity(function_count)` / `string_count` used raw `u32` values from the image. Now the preallocation is capped by remaining bytes (`function_count.min(remaining / 16)`, `string_count.min(remaining / 4)`), and the streaming decode reports truncation. | `crates/glyim-bytecode-vm/src/image.rs:369`, `:370`, `:415`, `:416` |
| Locals / arguments | **Was unbounded**: decoded `n_locals = u32::MAX` reached `vec![Value::Int(0); n_locals]` at run time. Now the decoder rejects locals/args above `MAX_LOCALS_PER_FUNCTION = 1 << 20`. | `crates/glyim-bytecode-vm/src/image.rs:87`, `:375`; allocation at `crates/glyim-bytecode-vm/src/lib.rs:1579` |
| Code length / blocks | `code_len` and block-table bytes are taken from the bounded input slice; block offsets are range-checked against `code_len`. | `crates/glyim-bytecode-vm/src/image.rs` |
| Call depth | `MAX_CALL_DEPTH = 1024` in the VM. | `crates/glyim-bytecode-vm/src/lib.rs:908` |
| Execution fuel | Available via `Vm::with_fuel`; **not enabled by default**. Callers that run a decoded untrusted image must attach a fuel budget (the fuzz target does). | `crates/glyim-bytecode-vm/src/lib.rs` (`with_fuel`) |
| `unsafe` | None in `image.rs`. | crate grep |

### 4.8 `glyip`: registry, checksums, archive extraction

| Control | Current state | Location |
|---|---|---|
| Checksum verification | SHA-256 over the `.crate` tarball; a missing checksum is refused. The digest comes from the lockfile/index entry. | `crates/glyip/src/dep.rs:301`, `:467` |
| Registry authentication | **None beyond TLS to the configured registry.** The checksum and the tarball arrive through the same channel, so a malicious registry can serve a matching checksum for malicious bytes. There is no signature/TUF/transparency-log verification. | `crates/glyip/src/dep.rs`, `crates/glyip/src/lockfile.rs` |
| Crate name / version validation | **Was absent**: names were interpolated into the fetch URL and `<cache>/registry/<name>/…` paths. Now names are 1–64 ASCII `[A-Za-z0-9_-]` and versions are constrained, so `../` and separators cannot escape the cache. | `crates/glyip/src/dep.rs:38`, `:54`, `:663`, `:1116` |
| Index download size | **Was unbounded**; now capped at 16 MiB with a bounded streaming read. | `crates/glyip/src/dep.rs:23`, `:402` |
| Tarball download size | **Was unbounded**; now capped at 64 MiB compressed with a bounded streaming read. | `crates/glyip/src/dep.rs:27`, `:452` |
| Decompression bomb | **Was unbounded** (`GzDecoder` straight into `tar::Archive::unpack`); now decompressed into memory under a 256 MiB cap before tar parsing. | `crates/glyip/src/dep.rs:32`, `:482` |
| Tar path policy | Entries are unpacked individually; absolute paths, `..`, root/prefix components, and any non-regular/non-directory entry (symlinks, hardlinks, devices) are rejected; `unpack_in` false is an error. | `crates/glyip/src/dep.rs:497`–`:530` |
| Git dependencies | Shell out to the system `git` with the URL/ref from `Glyip.toml` as separate argv elements (no shell). A malicious URL/ref is still interpreted by `git`; treat git deps as trusted input. | `crates/glyip/src/dep.rs:1150`+ |
| Path dependencies | Arbitrary local paths declared by the project; the project file is local-trusted input. | `crates/glyip/src/dep.rs` (`resolve_path_dep`) |

### 4.9 Supply chain

| Control | Current state | Location |
|---|---|---|
| Cargo-deny / cargo-audit / SBOM | CI job `supply-chain`; current evidence records zero vulnerabilities and 5 warnings. | `deny.toml`, `supply-chain/evidence.json`, `.github/workflows/ci.yml:552` |
| Unknown registries / git | `unknown-registry = "warn"`, `unknown-git = "deny"`; a Git dependency (the `async-lsp` fork) is pinned by rev. | `deny.toml`, `Cargo.lock` |
| Lockfile | `Cargo.lock` committed; workspace dependencies are pinned in the lockfile. | `Cargo.lock` |
| Build scripts | Cargo build scripts run arbitrary code by design; not executed by the Glyim compiler itself. | Cargo |

### 4.10 Caches, generators, interpreters

| Surface | Current state | Location |
|---|---|---|
| Compile cache | Content-addressed SHA-256 keys, lowercase hex; `<root>/objects/<key>.o`; 1 GiB default eviction budget. An attacker with write access to the cache directory can inject object code — the cache is trusted local state. | `crates/glyim-db/src/cache.rs:70`, `:188`, `:215`, `:264` |
| Smith generator | Pure deterministic function of `(profile, seed, size)`; `size` bounded to `1..=MAX_SIZE` (96). It is a test generator, not an untrusted-input parser. | `crates/glyim-smith/src/generator.rs:23`, `:87` |
| Const evaluator | Recursion limit plus while/loop iteration limits and an element budget. | `crates/glyim-const-eval/src/eval.rs:420`, `:1426`, `:1450`, `:1624` |
| MIR interpreter | Default `step_limit = 1_000_000`, `recursion_limit = 256`. | `crates/glyim-mir-interp/src/lib.rs:192` |
| Bytecode VM | `MAX_CALL_DEPTH = 1024`; optional fuel. | `crates/glyim-bytecode-vm/src/lib.rs:908` |

## 5. Findings from the 2026-12-28 audit

| # | Severity | Finding | Root cause | Fix / regression |
|---|---|---|---|---|
| F1 | Medium | Deeply nested `mod` / `use` trees could overflow the parser stack and abort the process (uncatchable SIGSEGV). | `parse_item` and `parse_use_tree` recursed outside the expression depth guard. | Guarded both with the 256-depth budget; tests in `crates/glyim-frontend/src/tests/depth_limit.rs` (`deep_module_nesting_is_bounded_not_a_crash`, `deep_use_tree_nesting_is_bounded_not_a_crash`). |
| F2 | Medium | Exponential macro breadth (macro expanding to two copies of itself) could exhaust memory despite the depth-128 limit. | No total expansion budget. | `MAX_MACRO_EXPANSIONS = 100_000` counter in the expander; test `exponential_macro_expansion_hits_budget`. |
| F3 | Medium | `include!`/`include_str!`/`include_bytes!` could read arbitrary host files (`/etc/hosts`, `../secret`). | No path policy; relative resolution joined without confinement. | Canonical confinement to the including file's directory, plus 64 MiB target cap; tests `include_paths_are_confined_to_the_source_directory`. |
| F4 | Medium | A 10-byte module image with `function_count = u32::MAX` caused a multi-GB `Vec::with_capacity`, aborting the host. | Untrusted count fed directly to allocation. | Preallocation bounded by remaining bytes; tests `hostile_function_count_is_rejected_before_allocation`, `hostile_string_count_is_rejected_before_allocation`. |
| F5 | Medium | A decoded module with `n_locals = u32::MAX` caused a multi-GB allocation when executed. | No limit on locals/args in the image decoder. | `MAX_LOCALS_PER_FUNCTION = 1 << 20`; `ImageError::TooManyLocals`; test `hostile_local_count_is_rejected`. |
| F6 | Medium | Glyip registry crate names were interpolated into URL/cache paths without validation (`../escape`). | Trusting `Glyip.toml` / index names as path components. | `validate_crate_name` / `validate_version_component`; tests in `crates/glyip/src/tests/dep_resolution.rs`. |
| F7 | Medium | Glyip fetched and decompressed unbounded responses (memory DoS / gzip bomb) and relied on tar defaults. | No size cap; bulk `unpack`. | 16 MiB index cap, 64 MiB tarball cap, 256 MiB decompressed cap; per-entry traversal/type rejection. |
| F8 | Low–Medium | Malformed (unterminated) string tokens could panic macro expansion via `[1..len-1]`. | Unguarded slicing in `concat!`, `concat_idents!`, `first_string_lit`. | `strip_string_quotes` helper; test `unterminated_string_literal_does_not_panic_expansion`. |
| F9 | Accepted risk | Proc-macro `cdylib`s execute arbitrary native code in-process. | Design: no sandbox. | Policy documented: opt-in via `--proc-macro-deps`; no claim of isolation. |
| F10 | Low (accepted) | LSP has no application-level frame size cap. | Framing delegated to `async-lsp`. | Documented residual risk; LSP is not a privilege boundary (same user). |
| F11 | Medium | Deeply parenthesized patterns bypassed the pattern depth guard and could overflow the parser stack. | The guard lived in `parse_pat_inner`, but the `(` arm recursed through `parse_pat` → `parse_pat_single` without entering it. | Depth guard moved to `parse_pat_single`; test `deep_pattern_nesting_is_bounded_not_a_crash`. |

## 6. Explicitly absent limits / residual risk

These are the places where the audit found no hard limit, or where the limit is
a policy decision rather than a mechanical gate:

- **Proc-macro sandbox:** none. A proc macro is trusted native code. The only
  gate is the explicit `--proc-macro-deps` flag.
- **Registry authenticity:** checksums are integrity-only and travel with the
  metadata they protect. There is no signature or pinning of the registry
  index. A compromised registry can serve arbitrary (checksum-matching) source.
- **LSP frame size:** no app-level maximum; `async-lsp` owns framing. The
  analysis queue is bounded (16) and document content is capped by
  `MAX_SOURCE_LEN` at the VFS.
- **`--emit=syntax`:** reads the input directly without the VFS size gate;
  no explicit byte cap (parser depth limits still apply).
- **Module loader:** no per-module byte cap and no numeric depth cap; a cycle
  guard and the filesystem's finite depth are the only guards.
- **`env!` / `option_env!`:** no allowlist. An untrusted source can embed
  build-environment values.
- **Bytecode VM fuel:** `decode_module` validates structure, but execution fuel
  is a caller option; run an untrusted image with `Vm::with_fuel`.
- **`include!` policy scope:** the confinement check only runs when the
  including file's path is known through the VFS. The compiler pipeline always
  sets it; standalone library calls with `FileId::BOGUS` retain the legacy
  path resolution for tests.

No ledger gap was opened for these: the registry is empty and these are
documented policy/accepted-risk boundaries rather than unwitnessed defects.
Any future code change that removes one of the mechanical limits above must
add a `ledger/gaps/known/*.toml` entry with a witness.

## 7. Fuzzing coverage

- `fuzz/fuzz_targets/fuzz_parse.rs` — lexer/parser/CST losslessness.
- `fuzz/fuzz_targets/fuzz_parse_tokens.rs` — grammar-shaped token sequences.
- `fuzz/fuzz_targets/fuzz_compile.rs` — full-pipeline ICE detector.
- `fuzz/fuzz_targets/fuzz_compile_smith.rs` — smith-generated + mutated programs.
- `fuzz/fuzz_targets/fuzz_mir_passes.rs` — MIR optimizer/interpreter chain.
- **New:** `fuzz/fuzz_targets/fuzz_image.rs` — `decode_module` on arbitrary
  bytes, then a fuelled VM run, so both the image decoder and the
  post-decode execution surface are fuzzed.

## 8. How to re-check this document

```bash
export LLVM_SYS_231_PREFIX=/opt/homebrew/opt/llvm@23
cargo test -p glyim-frontend --lib depth_limit
cargo test -p glyim-meta --lib
cargo test -p glyim-bytecode-vm --lib image
cargo test -p glyip --lib dep_resolution
cargo check -p glyip --features registry
```

Line numbers above refer to the tree at the commit that introduces this
document. When a limit moves, update the reference in the same PR.
