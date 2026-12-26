//! M0.6 repo-health metrics: deterministic source-tree measurements.
//!
//! The crate measures cheap, stable properties of the workspace's Rust
//! sources — code lines, test functions, documented public items, the
//! inline-allow count that the M0 zero-allow policy pins at zero, and the
//! five panic/unsafe/IR-hygiene counters the full M0.6 ratchet set adds
//! (non-test `unwrap`/`expect` calls, `unsafe` items, `from_raw` call
//! sites, public fields on IR structs, `HashMap` sites in compiler crates).
//! The binary emits `metrics/baseline.json` and CI's ratchet jobs compare
//! every future run against it (`--check`). Deliberately no parsing: all
//! metrics are lexical, order-independent, and gold-testable on fixture
//! strings so the contract cannot drift with the parser.

use std::path::Path;

use serde::Deserialize;

/// A snapshot of the workspace's measurable health properties.
///
/// Every field is a plain count so the JSON baseline is diffable and the
/// ratchet's comparisons are trivially explainable in a CI log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoMetrics {
    /// Number of `.rs` files under the scanned root (excluding `target/`).
    pub rust_files: usize,
    /// Non-blank source lines across all scanned `.rs` files.
    pub code_lines: usize,
    /// Public item declarations (`pub fn|struct|enum|trait|mod|const|type|use`).
    pub public_items: usize,
    /// Public items whose declaration is immediately preceded (possibly
    /// across attributes) by at least one `///` doc line.
    pub documented_items: usize,
    /// Inline `#[allow(..)]` / `#[expect(..)]` attributes. The M0 policy
    /// pins this at zero; the ratchet fails CI if it ever rises.
    pub inline_allows: usize,
    /// Test functions (`#[test]` / `#[tokio::test]` attributes).
    pub test_functions: usize,
    /// Workspace member count from the root manifest (informational only;
    /// excluded from the ratchet's directions).
    pub workspace_members: usize,
    /// Non-test `.unwrap()` / `.expect(` call sites (plan M0.6 "unwrap/
    /// expect/panic counts, non-test"; the M3.5 panic ratchet burns this
    /// down). Test code — `#[cfg(test)]` regions, `#[test]` functions, and
    /// files under a `tests/` directory — is excluded lexically.
    pub unwrap_count: usize,
    /// Production `unsafe` items (`unsafe fn` / `unsafe impl` /
    /// `unsafe trait` / `unsafe {`), test regions excluded (plan M0.6
    /// "unsafe counts"; the M3.6 unsafe policy drives this to the
    /// allow-list).
    pub unsafe_count: usize,
    /// `from_raw` call sites across the workspace (plan M0.6 "`from_raw`
    /// call sites"; M3.1's CT-1 codemod drives this to zero outside arena
    /// modules). Exact `from_raw(` calls only — `from_raw_parts` and other
    /// suffixed names are different APIs and not counted.
    pub from_raw_count: usize,
    /// Public fields on public structs in the IR crates (`glyim-mir`,
    /// `glyim-hir`): the M5.4 "public-field count on IR structs = 0" ratchet
    /// measures exactly this.
    pub public_ir_fields: usize,
    /// `HashMap` type-usage sites in compiler crates (paths under
    /// `crates/`): the M3.9 determinism ratchet drives std-`HashMap` out of
    /// the compiler in favor of `FxIndexMap`/`FxHashMap`. Tools are not
    /// compiler crates and are not counted.
    pub hash_map_hot_sites: usize,
}

impl RepoMetrics {
    /// Serialize to a JSON object with one key per metric.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "rust_files": self.rust_files,
            "code_lines": self.code_lines,
            "public_items": self.public_items,
            "documented_items": self.documented_items,
            "inline_allows": self.inline_allows,
            "test_functions": self.test_functions,
            "workspace_members": self.workspace_members,
            "unwrap_count": self.unwrap_count,
            "unsafe_count": self.unsafe_count,
            "from_raw_count": self.from_raw_count,
            "public_IR_fields": self.public_ir_fields,
            "HashMap_hot_sites": self.hash_map_hot_sites,
        })
    }

    /// Parse a metrics object produced by [`RepoMetrics::to_json`].
    ///
    /// # Errors
    ///
    /// Returns the serde error when the value is not an object with the
    /// twelve expected integer fields.
    pub fn from_json(v: &serde_json::Value) -> Result<Self, serde_json::Error> {
        Ok(Self {
            rust_files: serde_json::from_value(v["rust_files"].clone())?,
            code_lines: serde_json::from_value(v["code_lines"].clone())?,
            public_items: serde_json::from_value(v["public_items"].clone())?,
            documented_items: serde_json::from_value(v["documented_items"].clone())?,
            inline_allows: serde_json::from_value(v["inline_allows"].clone())?,
            test_functions: serde_json::from_value(v["test_functions"].clone())?,
            workspace_members: serde_json::from_value(v["workspace_members"].clone())?,
            unwrap_count: serde_json::from_value(v["unwrap_count"].clone())?,
            unsafe_count: serde_json::from_value(v["unsafe_count"].clone())?,
            from_raw_count: serde_json::from_value(v["from_raw_count"].clone())?,
            public_ir_fields: serde_json::from_value(v["public_IR_fields"].clone())?,
            hash_map_hot_sites: serde_json::from_value(v["HashMap_hot_sites"].clone())?,
        })
    }
}

/// Count non-blank lines: lines whose trimmed content is non-empty.
#[must_use]
pub fn count_code_lines(source: &str) -> usize {
    source.lines().filter(|l| !l.trim().is_empty()).count()
}

/// Count test attributes: each `#[test]` or `#[tokio::test]` occurrence that
/// is not inside a line comment or a doc comment.
#[must_use]
pub fn count_test_functions(source: &str) -> usize {
    let code = strip_line_comments(source);
    count_word_attr(&code, "#[test]") + count_word_attr(&code, "#[tokio::test]")
}

/// Count inline suppression attributes (`#[allow(` / `#[expect(`) outside
/// line comments. The M0 gate keeps this at zero for the whole workspace.
#[must_use]
pub fn count_inline_allows(source: &str) -> usize {
    let code = strip_line_comments(source);
    count_word_attr(&code, "#[allow(") + count_word_attr(&code, "#[expect(")
}

/// Count public item declarations. Lexical approximation: occurrences of
/// `pub ` followed by an item keyword at a code position.
#[must_use]
pub fn count_public_items(source: &str) -> usize {
    let code = strip_line_comments(source);
    ITEM_KEYWORDS
        .iter()
        .map(|kw| count_word_attr(&code, &format!("pub {kw}")))
        .sum()
}

/// Count public items that carry a doc comment: a `///` line that is
/// (possibly across `#[...]` attribute lines) immediately followed by a
/// `pub <item>` declaration line.
#[must_use]
pub fn count_documented_items(source: &str) -> usize {
    // Operate on raw lines: `///` doc lines ARE the signal here, so they must
    // survive (unlike the other counters, which strip comments first).
    let lines: Vec<&str> = source.lines().collect();
    let mut count = 0;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if !t.starts_with("pub ") || !is_item_line(t) {
            continue;
        }
        // Walk upwards over attributes; a `///` line must sit directly above
        // the attribute run (or the item itself).
        let mut j = i;
        let mut saw_doc = false;
        while j > 0 {
            let prev = lines[j - 1].trim_start();
            if prev.starts_with("#[") {
                j -= 1;
            } else {
                saw_doc = prev.starts_with("///");
                break;
            }
        }
        if saw_doc {
            count += 1;
        }
    }
    count
}

/// Measure a source tree: every `.rs` file outside `target/` contributes to
/// the text metrics; `workspace_members` counts `[workspace.members]`? No —
/// it counts top-level member directories declared in the root `Cargo.toml`
/// (string-match on quoted paths under `members = [ ... ]`).
///
/// `root` should be the workspace root; the walk is deterministic (sorted
/// directory traversal) so repeated runs on an unchanged tree agree.
#[must_use]
pub fn scan_tree(root: &Path) -> RepoMetrics {
    let mut rust_files = 0usize;
    let mut code_lines = 0usize;
    let mut public_items = 0usize;
    let mut documented_items = 0usize;
    let mut inline_allows = 0usize;
    let mut test_functions = 0usize;
    let mut unwrap_count = 0usize;
    let mut unsafe_count = 0usize;
    let mut from_raw_count = 0usize;
    let mut public_ir_fields = 0usize;
    let mut hashmap_sites = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            let path = e.path();
            let name = e.file_name();
            let lossy = name.to_string_lossy();
            if path.is_dir() {
                if lossy == "target" || lossy.starts_with('.') {
                    continue;
                }
                stack.push(path);
            } else if lossy.ends_with(".rs") {
                rust_files += 1;
                if let Ok(src) = std::fs::read_to_string(&path) {
                    code_lines += count_code_lines(&src);
                    public_items += count_public_items(&src);
                    documented_items += count_documented_items(&src);
                    inline_allows += count_inline_allows(&src);
                    test_functions += count_test_functions(&src);
                    // The non-test counters exclude test-only files
                    // entirely (`tests/` components); inside mixed files
                    // the counters strip `#[cfg(test)]` regions
                    // themselves.
                    if !is_test_file(&path) {
                        unwrap_count += count_unwrap_calls(&src);
                        unsafe_count += count_unsafe_items(&src);
                        from_raw_count += count_from_raw_calls(&src);
                        if is_compiler_crate_file(&path) {
                            hashmap_sites += count_hashmap_sites(&src);
                        }
                        if is_ir_file(&path) {
                            public_ir_fields += count_public_fields(&strip_test_regions(&src));
                        }
                    }
                }
            }
        }
    }
    RepoMetrics {
        rust_files,
        code_lines,
        public_items,
        documented_items,
        inline_allows,
        test_functions,
        workspace_members: count_workspace_members(root),
        unwrap_count,
        unsafe_count,
        from_raw_count,
        public_ir_fields,
        hash_map_hot_sites: hashmap_sites,
    }
}

/// Count quoted member paths in the root manifest's `members = [ ... ]`
/// table. Informational only.
#[must_use]
pub fn count_workspace_members(root: &Path) -> usize {
    let Ok(manifest) = std::fs::read_to_string(root.join("Cargo.toml")) else {
        return 0;
    };
    let Some(start) = manifest.find("members = [") else {
        return 0;
    };
    let rest = &manifest[start + "members = [".len()..];
    let Some(end) = rest.find(']') else {
        return 0;
    };
    rest[..end].matches('"').count() / 2
}

/// A file whose path carries a `tests` component or a `tests.rs` file name
/// is test-only (`tests/` integration targets and the `src/tests/` /
/// `mod tests;` unit-test layouts this repo uses): the non-test panic/unsafe
/// ratchets exclude it entirely.
fn is_test_file(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "tests")
        || path.file_name().is_some_and(|n| n == "tests.rs")
}

/// Whether `name` is a `.rs` source file, compared case-insensitively so
/// `FOO.RS` (a stray Windows artifact) is still picked up. The CT-8
/// ratchet walks the whole tree, so the extension check must be the
/// `case_sensitive_file_extension_comparisons`-clean form.
#[must_use]
fn is_rust_file_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
}

/// The IR crates whose public-struct fields the M5.4 ratchet counts.
fn is_ir_file(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str() == "glyim-mir" || c.as_os_str() == "glyim-hir")
}

/// Compiler crates for the `HashMap` determinism ratchet: everything under
/// `crates/`. Tools are infrastructure, not compiler hot paths.
fn is_compiler_crate_file(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "crates")
}

/// Net brace delta of one line, ignoring braces inside string literals so
/// format strings cannot unbalance the region tracking, plus the number of
/// braces OPENED on the line (a single-line `fn f() { .. }` has net zero
/// but did open a region). `in_string` persists across the lines of one
/// file (a string may span lines).
fn brace_delta(line: &str, in_string: &mut bool) -> (i32, i32) {
    let mut delta = 0;
    let mut opens = 0;
    let mut skip_until = 0usize;
    for (i, c) in line.char_indices() {
        if i < skip_until {
            continue;
        }
        if *in_string {
            match c {
                '\\' => skip_until = i + 2,
                '"' => *in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => *in_string = true,
            '\'' => {
                if let Some(end) = char_literal_end(line, i) {
                    skip_until = end;
                }
            }
            '{' => {
                delta += 1;
                opens += 1;
            }
            '}' => delta -= 1,
            _ => {}
        }
    }
    (delta, opens)
}

/// Exclusive end offset of a Rust char literal (or escape sequence) that
/// starts at `start`, or `None` when the apostrophe is a lifetime/label.
/// A char literal such as `'"'` would otherwise open a bogus string that
/// persists to the end of the file.
fn char_literal_end(line: &str, start: usize) -> Option<usize> {
    let mut chars = line[start + 1..].char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        for (i, c) in chars {
            if c == '\'' {
                return Some(start + 1 + i + 1);
            }
        }
        None
    } else {
        let (i, c) = chars.next()?;
        (c == '\'').then_some(start + 1 + i + 1)
    }
}

/// Whether `trimmed` starts a `mod` or `fn` item once visibility
/// (`pub`, `pub(crate)`, `pub(super)`, …) and item modifiers (`const`,
/// `async`, `unsafe`, `extern`, `default`) are stripped. A `#[cfg(test)]`
/// helper is often `pub(crate) fn`, so a fixed prefix list misses it and
/// leaves test-only bodies in the non-test counters.
fn is_mod_or_fn_decl(trimmed: &str) -> bool {
    let mut rest = trimmed;
    loop {
        if let Some(after) = rest.strip_prefix("pub") {
            let after_trim = after.trim_start();
            if let Some(inner) = after_trim.strip_prefix('(') {
                let Some(close) = inner.find(')') else {
                    return false;
                };
                rest = inner[close + 1..].trim_start();
                continue;
            }
            if after_trim.len() != after.len() {
                rest = after_trim;
                continue;
            }
        }
        let mut progressed = false;
        for kw in ["const", "async", "unsafe", "extern", "default"] {
            if let Some(after) = rest.strip_prefix(kw) {
                if after.starts_with(|c: char| c.is_whitespace()) {
                    rest = after.trim_start();
                    progressed = true;
                }
            }
        }
        if !progressed {
            break;
        }
    }
    rest.starts_with("mod ") || rest.starts_with("fn ")
}

/// Remove test-only regions from `source` so the non-test counters see
/// production code: `#[cfg(test)]`-gated items (`mod tests` and friends)
/// and `#[test]` / `#[tokio::test]`-annotated functions. Lexical, not a
/// parse: the region extent is the brace block opened by the gated
/// declaration, tracked string-aware, so the result is deterministic for a
/// given input and testable on fixture strings.
fn strip_test_regions(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_string = false;
    let mut depth = 0i32;
    // When set, lines are inside a skipped region until brace depth returns
    // to the recorded value AND the region's opening brace was seen (a
    // multi-line declaration signature delays the opening brace).
    let mut skip_until: Option<i32> = None;
    let mut region_opened = false;
    // Saw `#[cfg(test)]` / `#[test]` on a previous line; the next
    // non-attribute line decides whether it gates a region.
    let mut pending_cfg_test = false;
    let mut pending_test_fn = false;

    let mut strip_in_string = false;
    for line in source.lines() {
        // Trim BOTH ends here: a trailing `\n` would break `ends_with(';')`
        // below and leave a body-less `mod tests;` gating a phantom region
        // that never closes (silently dropping all code after it).
        let code = strip_line_comments_line(line, &mut strip_in_string);
        let trimmed = code.trim();

        if let Some(target) = skip_until {
            let (delta, opens) = brace_delta(&code, &mut in_string);
            depth += delta;
            if opens > 0 {
                region_opened = true;
            }
            if region_opened && depth <= target {
                skip_until = None;
                region_opened = false;
            }
            continue;
        }

        // Attribute/decorator triggers only fire when the line does not
        // start inside a string literal carried over from a previous line:
        // fixture templates in test-writer crates embed `#[test]`-shaped
        // text inside string constants, and treating that as a gate would
        // silently skip real production code below it.
        let at_code_start = !in_string;
        if at_code_start && trimmed.starts_with("#[cfg(test)]") {
            pending_cfg_test = true;
            continue;
        }
        if at_code_start
            && (trimmed.starts_with("#[test]") || trimmed.starts_with("#[tokio::test]"))
        {
            pending_test_fn = true;
            continue;
        }
        if trimmed.is_empty() {
            // Keep any pending gate across blank lines.
            continue;
        }
        if at_code_start && trimmed.starts_with("#[") {
            // Another attribute (e.g. `#[should_panic]` between `#[test]`
            // and the fn): pass through, keep the pending gate.
            out.push_str(line);
            out.push('\n');
            continue;
        }

        let decl = pending_cfg_test && is_mod_or_fn_decl(trimmed);
        let test_fn = pending_test_fn && is_mod_or_fn_decl(trimmed);
        pending_cfg_test = false;
        pending_test_fn = false;

        if (decl || test_fn) && trimmed.ends_with(';') {
            // Body-less gated declaration (`#[cfg(test)] mod tests;`): the
            // region is exactly this line.
            continue;
        }
        if decl || test_fn {
            skip_until = Some(depth);
            region_opened = false;
            let (delta, opens) = brace_delta(&code, &mut in_string);
            depth += delta;
            if opens > 0 {
                region_opened = true;
            }
            if region_opened && depth <= skip_until.unwrap_or(i32::MAX) {
                skip_until = None;
                region_opened = false;
            }
            continue;
        }

        out.push_str(line);
        out.push('\n');
        depth += brace_delta(&code, &mut in_string).0;
    }
    out
}

/// Count non-overlapping occurrences of `needle` in `code` where the
/// character before is not a word character (so `FxHashMap` does not match
/// `HashMap`), and — when the needle itself ends on a word character — the
/// character after is not a word character either (so `HashMapExt` does
/// not match either).
fn count_word(code: &str, needle: &str) -> usize {
    let ends_on_word = needle
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut count = 0;
    let mut start = 0;
    while let Some(pos) = code[start..].find(needle) {
        let abs = start + pos;
        let end = abs + needle.len();
        let before_ok = abs == 0
            || !code[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let after_ok = !ends_on_word
            || code[end..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if before_ok && after_ok {
            count += 1;
        }
        start = end;
    }
    count
}

/// Count non-test `.unwrap()` / `.expect(` call sites: test regions
/// (`#[cfg(test)]` items, `#[test]` functions, `tests/` files are handled
/// by the caller) are stripped first, then the two call shapes are counted
/// outside comments. `.unwrap_or(..)` and friends do not match.
#[must_use]
pub fn count_unwrap_calls(source: &str) -> usize {
    let code = strip_line_comments(&strip_test_regions(source));
    let unwraps = code.matches(concat!(".unwrap", "()")).count();
    let expects = code.matches(concat!(".expect", "(")).count();
    unwraps + expects
}

/// Count non-test `panic!` macro call sites (with the same test-region
/// and comment stripping as [`count_unwrap_calls`]).
#[must_use]
pub fn count_panic_calls(source: &str) -> usize {
    let code = strip_line_comments(&strip_test_regions(source));
    count_word(&code, concat!("panic", "!"))
}

/// Count production `panic!` macro call sites across the workspace tree:
/// walks deterministically, skips `target/`, dot-dirs, and `tests/` files,
/// and strips `#[cfg(test)]` regions and line comments per file. This is the
/// `panic` clause of RG-07 (the companion of [`count_unwrap_calls`] and
/// [`count_unsafe_outside_allowlist`]).
#[must_use]
pub fn count_panic_sites(root: &Path) -> usize {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut total = 0usize;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut listed: Vec<_> = read.filter_map(Result::ok).collect();
        listed.sort_by_key(std::fs::DirEntry::file_name);
        for e in listed {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name == "target" || name.starts_with('.') {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !is_rust_file_name(&name) || is_test_file(&path) {
                continue;
            }
            if let Ok(src) = std::fs::read_to_string(&path) {
                total += count_panic_calls(&src);
            }
        }
    }
    total
}

/// Count production `unsafe` items: `unsafe fn` / `unsafe impl` /
/// `unsafe trait` declarations and `unsafe {` blocks, outside comments and
/// test regions. The word-boundary prefix check keeps prose like
/// `is_unsafe` from matching.
#[must_use]
pub fn count_unsafe_items(source: &str) -> usize {
    let code = strip_line_comments(&strip_test_regions(source));
    ["unsafe fn", "unsafe impl", "unsafe trait", "unsafe {"]
        .iter()
        .map(|kw| count_word(&code, kw))
        .sum()
}

// ===========================================================================
// M3.6 — the unsafe-allowlist ratchet (plan §5.2 CT-8, §6 M3.6)
// ===========================================================================
//
// `forbid(unsafe_code)` (the workspace-level lint this milestone installs)
// refuses new `unsafe` in the compiler at compile time, but a ratchet's
// job is the *witness* side: this module counts the production `unsafe`
// items that survive outside the allow-listed FFI boundary crates and
// fails CI if any reappear. The plan's CT-8 target is "`glyim-runtime`
// FFI + a tiny LLVM-FFI shim only", so `ledger/unsafe-allowlist.toml`
// names exactly those crates; every other compiler crate must keep a
// zero `unsafe` surface. The two layers compose: the lint stops the
// regression at the keystroke, the ratchet stops it at the merge (a
// crate that slips an `allow(unsafe_code)` wedge past review still
// fails the ratchet — the registry, not the lint, owns the boundary).

/// Schema tag pinned for the unsafe-allowlist file shape (mirrors the
/// `glyim.ledger-*` schema tags the ledger registries use).
pub const UNSAFE_ALLOWLIST_SCHEMA: &str = "glyim.unsafe-allowlist/1";

/// `ledger/unsafe-allowlist.toml` — the registry of crates permitted to
/// contain `unsafe` (plan §5.2 CT-8: "`ledger/unsafe-allowlist.toml`:
/// crate+module"). `deny_unknown_fields` keeps the file honest: a typo'd
/// key is rejected at load time, never silently ignored into an empty
/// allow-list that would then fail every crate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsafeAllowlist {
    /// Schema version tag — must equal [`UNSAFE_ALLOWLIST_SCHEMA`].
    schema: String,
    /// The allow-listed crates, each with a one-line `rationale` (the
    /// review artifact the plan's C9 "gates never weaken" demands when
    /// the FFI boundary widens).
    #[serde(rename = "allow")]
    allows: Vec<AllowEntry>,
}

/// One allow-listed crate entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowEntry {
    /// The crate name as it appears in the workspace `members` list
    /// (e.g. `glyim-runtime`), not the directory path. `crate` is a Rust
    /// keyword so the TOML key is `crate` and the field is `crate_name`;
    /// `#[serde(rename = "crate")]` bridges them.
    #[serde(rename = "crate")]
    crate_name: String,
    /// Why this crate's `unsafe` is load-bearing and cannot be removed
    /// (the FFI boundary it guards). The ratchet does not validate the
    /// prose; it only requires a non-empty string so an entry without a
    /// stated reason is rejected at load.
    rationale: String,
}

impl UnsafeAllowlist {
    /// Load and validate `ledger/unsafe-allowlist.toml`. A missing file,
    /// a malformed TOML, a wrong schema tag, a duplicate crate, or any
    /// `deny_unknown_fields` violation is a hard error — the ratchet
    /// refuses to run against an absent or malformed registry rather
    /// than silently treating the whole workspace as allow-listed.
    ///
    /// # Errors
    ///
    /// Returns a single-line diagnostic string (the ratchet test wraps
    /// it in `.expect(...)` with the plan `DoD`, so the failure names the
    /// remedy: create or fix `ledger/unsafe-allowlist.toml`).
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let parsed: Self = toml::from_str(&raw).map_err(|e| {
            format!(
                "{} is not valid TOML for the unsafe-allowlist schema: {e}",
                path.display(),
            )
        })?;
        if parsed.schema != UNSAFE_ALLOWLIST_SCHEMA {
            return Err(format!(
                "{} schema tag is `{}` but the ratchet pins `{}` — regenerate the file \
                 from the schema in `tools/glyim-metrics/src/lib.rs`",
                path.display(),
                parsed.schema,
                UNSAFE_ALLOWLIST_SCHEMA,
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &parsed.allows {
            if entry.crate_name.is_empty() {
                return Err(format!(
                    "{}: an `[[allow]]` entry has an empty `crate` — the FFI boundary \
                     crate must be named",
                    path.display(),
                ));
            }
            if entry.rationale.trim().is_empty() {
                return Err(format!(
                    "{}: `[[allow]]` entry `{}` has no `rationale` — plan C9 requires a \
                     stated reason when the FFI boundary widens",
                    path.display(),
                    entry.crate_name,
                ));
            }
            if !seen.insert(&entry.crate_name) {
                return Err(format!(
                    "{}: `[[allow]]` entry `{}` is declared twice — the allow-list is a \
                     set, duplicates widen the boundary silently",
                    path.display(),
                    entry.crate_name,
                ));
            }
        }
        Ok(parsed)
    }

    /// The sorted list of allow-listed crate names (the FFI boundary).
    /// Sorted so the ratchet's failure message and the registry's
    /// `allowed_crates()` stay byte-identical across runs (plan C6:
    /// deterministic by construction).
    #[must_use]
    pub fn allowed_crates(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.allows.iter().map(|e| e.crate_name.as_str()).collect();
        names.sort_unstable();
        names
    }

    /// Whether `crate_name` (the workspace member name, e.g.
    /// `glyim-runtime`) is on the allow-list.
    #[must_use]
    pub fn allows_crate(&self, crate_name: &str) -> bool {
        self.allows.iter().any(|e| e.crate_name == crate_name)
    }
}

/// The crate name a `.rs` file lives in, read off its path: the path
/// component after `crates/` (compiler crates) or `tools/` (tool crates).
/// Files outside those roots (e.g. `build.rs`, `fuzz/`) yield `None` and
/// are excluded from the ratchet — the plan's CT-8 targets the compiler
/// and its tooling, not the build harness or fuzz farm.
///
/// Only `Component::Normal` segments are matched, so a `..`-bearing root
/// (e.g. `tools/glyim-metrics/../..` as the test sees it) does not trip
/// the `tools` arm on the *rel prefix* and report every file as
/// `glyim-metrics`.
#[must_use]
fn crate_name_of(path: &Path) -> Option<String> {
    use std::path::Component;
    let mut it = path.components();
    while let Some(c) = it.next() {
        let Component::Normal(seg) = c else {
            continue;
        };
        let s = seg.to_string_lossy();
        if s == "crates" || s == "tools" {
            for next in it {
                if let Component::Normal(name) = next {
                    return Some(name.to_string_lossy().to_string());
                }
                // Skip `CurDir`/`ParentDir`/`RootDir` after the marker
                // (a `crates/../tools/..`-style path would otherwise
                // return the wrong segment).
            }
            return None;
        }
    }
    None
}

/// One `unsafe` item the ratchet found outside the allow-list: the file,
/// the line, the crate, and the matched keyword. Sorted by (crate, path,
/// line) so the ratchet's failure render is deterministic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeOutsideEntry {
    /// The crate name (workspace member) the file lives in.
    pub crate_name: String,
    /// The file path, relative to the scanned root.
    pub path: String,
    /// 1-based line number of the `unsafe` item.
    pub line: usize,
    /// The matched keyword (`"unsafe fn"` / `"unsafe impl"` /
    /// `"unsafe trait"` / `"unsafe {"`).
    pub keyword: &'static str,
}

/// The result of counting `unsafe` outside the allow-list across a tree:
/// the total count and the per-site entries (sorted, deterministic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeOutsideCount {
    /// Total production `unsafe` items in non-allow-listed crates.
    pub total: usize,
    /// The per-site entries, sorted by (crate, path, line).
    pub entries: Vec<UnsafeOutsideEntry>,
}

/// Count production `unsafe` items outside the allow-listed crates across
/// the scanned tree. Walks `root` deterministically (sorted directory
/// traversal), skips `target/`, dot-dirs, and `tests/` files, strips
/// `#[cfg(test)]` regions and line comments per file, and counts the four
/// `unsafe` item shapes — but only in crates NOT on the allow-list.
///
/// The plan's `CT-8` `DoD` is "`unsafe` outside allow-list = 0": this is the
/// function the ratchet test calls; its `total` field must be zero.
///
/// `root` is canonicalized first so a `..`-bearing caller path (the
/// ratchet test's `CARGO_MANIFEST_DIR/../..` is exactly that) does not
/// trip `crate_name_of`'s `crates`/`tools` matcher on the rel prefix —
/// without canonicalization, `tools/glyim-metrics/../..` would label
/// every file `glyim-metrics`.
#[must_use]
pub fn count_unsafe_outside_allowlist(
    root: &Path,
    allowlist: &UnsafeAllowlist,
) -> UnsafeOutsideCount {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let keywords: [&str; 4] = ["unsafe fn", "unsafe impl", "unsafe trait", "unsafe {"];
    let mut entries: Vec<UnsafeOutsideEntry> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut listed: Vec<_> = read.filter_map(Result::ok).collect();
        listed.sort_by_key(std::fs::DirEntry::file_name);
        for e in listed {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name == "target" || name.starts_with('.') {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !is_rust_file_name(&name) || is_test_file(&path) {
                continue;
            }
            let Some(crate_name) = crate_name_of(&path) else {
                continue;
            };
            if allowlist.allows_crate(&crate_name) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&path) else {
                continue;
            };
            // Strip test regions, then string-literal contents (so the
            // `"unsafe {"` keyword array in `count_unsafe_items` and
            // doc examples are not counted), then line comments: the
            // ratchet must not count its own string-literal `unsafe` as
            // production `unsafe`.
            let stripped = strip_line_comments(&strip_string_literals(&strip_test_regions(&src)));
            for (idx, line) in stripped.lines().enumerate() {
                for kw in keywords {
                    if line_contains_word(line, kw) {
                        entries.push(UnsafeOutsideEntry {
                            crate_name: crate_name.clone(),
                            path: path
                                .strip_prefix(&root)
                                .unwrap_or(&path)
                                .display()
                                .to_string(),
                            line: idx + 1,
                            keyword: kw,
                        });
                    }
                }
            }
        }
    }
    // Deterministic order: (crate, path, line) — the ratchet's failure
    // message is the review artifact, so it must be byte-stable across
    // runs and machines (plan C6).
    entries.sort_by(|a, b| {
        a.crate_name
            .cmp(&b.crate_name)
            .then(a.path.cmp(&b.path))
            .then(a.line.cmp(&b.line))
    });
    let total = entries.len();
    UnsafeOutsideCount { total, entries }
}

/// Whether `line` contains `needle` at a word boundary (so `is_unsafe`
/// does not match `unsafe`). A single-line slice of the already
/// comment-stripped source, so no string-tracking is needed here.
fn line_contains_word(line: &str, needle: &str) -> bool {
    let Some(pos) = line.find(needle) else {
        return false;
    };
    let before_ok = pos == 0
        || !line[..pos]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let end = pos + needle.len();
    let ends_on_word = needle
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let after_ok = !ends_on_word
        || line[end..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    before_ok && after_ok
}

/// Replace the contents of every `"..."` string literal with empty,
/// honouring `\"` escapes, so the ratchet does not count the string
/// `"unsafe {` (an array-literal entry in `count_unsafe_items`'s own
/// keyword list, or a doc example) as a production `unsafe` item. A
/// string opened on one line is closed on the same line — Rust string
/// literals do not span lines without a continuation, and the comment
/// stripper has already removed the `//` that would have hidden a
/// closing quote. The result is line-count-preserving so the ratchet's
/// reported line numbers still index into the source.
fn strip_string_literals(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_string = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if in_string {
                if c == '\\' {
                    // Skip the escaped char (e.g. `\"`, `\\`).
                    chars.next();
                } else if c == '"' {
                    in_string = false;
                    out.push('"');
                }
                // Drop the in-string content.
                continue;
            }
            out.push(c);
            if c == '"' {
                in_string = true;
            }
        }
        out.push('\n');
    }
    out
}

/// Count `from_raw(` call sites outside comments and test regions. Only
/// the exact name matches — `from_raw_parts` is a different API and is not
/// a CT-1 codemod site, and neither are the std smart-pointer reclamation
/// constructors `Arc::from_raw` / `Rc::from_raw` / `Box::from_raw` /
/// `Weak::from_raw` (plan M3.1 / CT-1 targets compiler *ID* constructors;
/// the std APIs take raw pointers, not slot indices).
#[must_use]
pub fn count_from_raw_calls(source: &str) -> usize {
    let code = strip_line_comments(&strip_test_regions(source));
    const STD_RECLAMATION: [&str; 4] = ["Arc::", "Rc::", "Box::", "Weak::"];
    let mut count = 0;
    let mut start = 0;
    while let Some(pos) = code[start..].find("from_raw") {
        let abs = start + pos;
        let end = abs + "from_raw".len();
        let before_ok = abs == 0
            || !code[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let call = code[end..].trim_start().starts_with('(');
        let std_api = before_ok && STD_RECLAMATION.iter().any(|q| code[..abs].ends_with(q));
        if before_ok && call && !std_api {
            count += 1;
        }
        start = end;
    }
    count
}

/// Count `pub ` fields on public structs in one source file. A struct
/// header (`pub struct`, also qualified `pub(crate)` / `pub(super)`) opens
/// a body at its `{`; every `pub`/`pub(crate)`/`pub(super)`-prefixed line
/// inside the body until it closes is a public field, and fields declared
/// on the header line itself count too (one-line structs). Lexical
/// approximation: a multi-line struct header (rare in this codebase) and
/// braces inside field types are not tracked, and both only ever
/// under-count.
#[must_use]
pub fn count_public_fields(source: &str) -> usize {
    let is_field_line = |t: &str| {
        t.starts_with("pub ") || t.starts_with("pub(crate) ") || t.starts_with("pub(super) ")
    };
    let code = strip_line_comments(source);
    let mut count = 0;
    let mut in_struct = false;
    let mut depth = 0i32;
    let mut in_string = false;
    for line in code.lines() {
        let t = line.trim_start();
        let (delta, _opens) = brace_delta(line, &mut in_string);
        if in_struct {
            depth += delta;
            if depth > 0 && is_field_line(t) {
                count += 1;
            }
            if depth <= 0 {
                in_struct = false;
                depth = 0;
            }
            continue;
        }
        let is_header = t.starts_with("pub struct")
            || t.starts_with("pub(crate) struct")
            || t.starts_with("pub(super) struct");
        if !is_header {
            continue;
        }
        let Some(open) = line.find('{') else {
            // Multi-line header: the body opens on a later line, which is
            // not tracked (under-count, never over-count).
            continue;
        };
        // Fields on the header line itself (`pub struct S { pub a: u8 }`).
        count += line[open..].matches("pub ").count();
        depth += delta;
        if depth > 0 {
            in_struct = true;
        }
    }
    count
}

/// Count `HashMap` type-usage sites (imports, type positions, method-less
/// type mentions) outside comments. `FxHashMap` and `HashMapExt`-style
/// names do not match (word-boundary prefix check).
#[must_use]
pub fn count_hashmap_sites(source: &str) -> usize {
    let code = strip_line_comments(source);
    count_word(&code, "HashMap")
}

/// One metric regression against the baseline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Regression {
    /// Metric name (matches the JSON key).
    pub metric: &'static str,
    /// Baseline value.
    pub baseline: usize,
    /// Current value.
    pub current: usize,
}

/// The M0.6 ratchet: compare current metrics against the baseline.
#[derive(Debug, Clone, Copy)]
pub struct Ratchet;

impl Ratchet {
    /// Compare `current` against `baseline`.
    ///
    /// Directions per metric:
    /// - higher-is-better (regression on decrease): `rust_files`,
    ///   `code_lines`, `public_items`, `documented_items`,
    ///   `test_functions`
    /// - lower-is-better (regression on increase): `inline_allows`,
    ///   `unwrap_count`, `unsafe_count`, `from_raw_count`,
    ///   `public_IR_fields`, `HashMap_hot_sites`
    /// - informational (never regresses): `workspace_members`
    #[must_use]
    pub fn check(current: &RepoMetrics, baseline: &RepoMetrics) -> Vec<Regression> {
        let mut out = Vec::new();
        let higher: [(&'static str, usize, usize); 5] = [
            ("rust_files", current.rust_files, baseline.rust_files),
            ("code_lines", current.code_lines, baseline.code_lines),
            ("public_items", current.public_items, baseline.public_items),
            (
                "documented_items",
                current.documented_items,
                baseline.documented_items,
            ),
            (
                "test_functions",
                current.test_functions,
                baseline.test_functions,
            ),
        ];
        for (metric, cur, base) in higher {
            if cur < base {
                out.push(Regression {
                    metric,
                    baseline: base,
                    current: cur,
                });
            }
        }
        let lower: [(&'static str, usize, usize); 6] = [
            (
                "inline_allows",
                current.inline_allows,
                baseline.inline_allows,
            ),
            ("unwrap_count", current.unwrap_count, baseline.unwrap_count),
            ("unsafe_count", current.unsafe_count, baseline.unsafe_count),
            (
                "from_raw_count",
                current.from_raw_count,
                baseline.from_raw_count,
            ),
            (
                "public_IR_fields",
                current.public_ir_fields,
                baseline.public_ir_fields,
            ),
            (
                "HashMap_hot_sites",
                current.hash_map_hot_sites,
                baseline.hash_map_hot_sites,
            ),
        ];
        for (metric, cur, base) in lower {
            if cur > base {
                out.push(Regression {
                    metric,
                    baseline: base,
                    current: cur,
                });
            }
        }
        out
    }
}

const ITEM_KEYWORDS: [&str; 8] = [
    "fn", "struct", "enum", "trait", "mod", "const", "type", "use",
];

fn is_item_line(trimmed: &str) -> bool {
    let rest = trimmed.strip_prefix("pub ").unwrap_or(trimmed);
    // skip `pub(crate)`-style qualified visibility
    let rest = if rest.starts_with('(') {
        match rest.find(')') {
            Some(i) => rest[i + 1..].trim_start(),
            None => return false,
        }
    } else {
        rest
    };
    ITEM_KEYWORDS.iter().any(|kw| {
        rest.starts_with(kw)
            && rest
                .get(kw.len()..)
                .is_some_and(|after| after.starts_with(|c: char| c.is_whitespace() || c == '{'))
    })
}

/// Remove `//` line comments (including `///` doc lines) so prose mentions
/// of attributes are not counted. String literals are left untouched: the
/// counted markers (`#[allow(` etc.) never legitimately appear inside a
/// string literal in this workspace's sources.
fn strip_line_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_string = false;
    for line in source.lines() {
        out.push_str(&strip_line_comments_line(line, &mut in_string));
        out.push('\n');
    }
    out
}

/// Strip one line's `//` comment, carrying `in_string` across lines: a Rust
/// string literal may span lines and contain `//`. Resetting the state per
/// line would cut inside the literal, orphan the closing quote, and leave
/// the string state of `brace_delta` stuck for the rest of the file, hiding
/// every later `#[cfg(test)]` region from the non-test counters.
fn strip_line_comments_line(line: &str, in_string: &mut bool) -> String {
    let mut escaped = false;
    let mut skip_until = 0usize;
    let mut cut = line.len();
    for (i, c) in line.char_indices() {
        if i < skip_until {
            continue;
        }
        if *in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                *in_string = false;
            }
            continue;
        }
        match c {
            '"' => *in_string = true,
            '\'' => {
                if let Some(end) = char_literal_end(line, i) {
                    skip_until = end;
                }
            }
            '/' if line[i..].starts_with("//") => {
                cut = i;
                break;
            }
            _ => {}
        }
    }
    if cut < line.len() {
        // Everything after `//` was a comment; the line cannot leave a
        // string open.
        *in_string = false;
    }
    line[..cut].to_string()
}

/// Count occurrences of `needle` in `code` where the character before the
/// occurrence is line-start-ish (only whitespace between the line start and
/// the needle), so prose embeddings do not match.
fn count_word_attr(code: &str, needle: &str) -> usize {
    let mut count = 0;
    for line in code.lines() {
        let t = line.trim_start();
        if t.starts_with(needle) {
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------
    // count_code_lines
    // ------------------------------------------------------------------

    #[test]
    fn code_lines_counts_non_blank_lines_only() {
        assert_eq!(count_code_lines(""), 0);
        assert_eq!(count_code_lines("\n\n\n"), 0);
        assert_eq!(count_code_lines("   \n\t\n"), 0);
        assert_eq!(count_code_lines("fn main() {}\n"), 1);
        assert_eq!(count_code_lines("a\n\nb\n  \nc\n"), 3);
    }

    #[test]
    fn code_lines_without_trailing_newline_counts_last_line() {
        assert_eq!(count_code_lines("a\nb"), 2);
    }

    // ------------------------------------------------------------------
    // count_test_functions
    // ------------------------------------------------------------------

    #[test]
    fn test_functions_counts_test_and_tokio_test() {
        let src = "#[test]\nfn a() {}\n\n#[tokio::test]\nasync fn b() {}\n";
        assert_eq!(count_test_functions(src), 2);
    }

    #[test]
    fn test_functions_ignores_prose_mentions() {
        let src = "/// An `#[test]` helper doc.\nfn helper() {}\n";
        assert_eq!(count_test_functions(src), 0);
    }

    #[test]
    fn test_functions_counts_each_attribute_once() {
        let src = "#[test]\n#[should_panic]\nfn a() {}\n";
        assert_eq!(count_test_functions(src), 1);
    }

    // ------------------------------------------------------------------
    // count_inline_allows — the zero-allow policy's measurement
    // ------------------------------------------------------------------

    #[test]
    fn inline_allows_counts_allow_and_expect_attributes() {
        let src = "#[allow(dead_code)]\nfn a() {}\n#[expect(unused)]\nfn b() {}\n";
        assert_eq!(count_inline_allows(src), 2);
    }

    #[test]
    fn inline_allows_ignores_doc_comment_mentions() {
        let src = "/// Never write `#[allow(..)]` inline.\nfn a() {}\n";
        assert_eq!(count_inline_allows(src), 0);
    }

    #[test]
    fn inline_allows_ignores_manifest_style_lines_in_rs() {
        // A lint *name* in prose or a cfg_attr in a comment must not count.
        let src = "// the #[allow] here is inside a line comment\nfn a() {}\n";
        assert_eq!(count_inline_allows(src), 0);
    }

    // ------------------------------------------------------------------
    // count_public_items / count_documented_items
    // ------------------------------------------------------------------

    #[test]
    fn public_items_counts_item_keywords() {
        let src = concat!(
            "pub fn a() {}\n",
            "pub struct S;\n",
            "pub enum E { A }\n",
            "pub trait T {}\n",
            "pub mod m {}\n",
            "pub const C: u8 = 0;\n",
            "pub type Alias = u8;\n",
            "pub use crate::x;\n",
            "fn private() {}\n",
        );
        assert_eq!(count_public_items(src), 8);
    }

    #[test]
    fn documented_items_counts_doc_preceded_public_items() {
        let src = concat!("/// Documented.\npub fn a() {}\n", "pub fn b() {}\n");
        assert_eq!(count_public_items(src), 2);
        assert_eq!(count_documented_items(src), 1);
    }

    #[test]
    fn documented_items_requires_adjacent_doc_line() {
        // A doc comment separated by a blank line does NOT document the item.
        let src = "/// Detached.\n\npub fn a() {}\n";
        assert_eq!(count_documented_items(src), 0);
    }

    #[test]
    fn documented_items_skips_attribute_lines_between_doc_and_item() {
        let src = "/// Documented.\n#[must_use]\npub fn a() {}\n";
        assert_eq!(count_documented_items(src), 1);
    }

    // ------------------------------------------------------------------
    // RepoMetrics JSON round-trip
    // ------------------------------------------------------------------

    #[test]
    fn metrics_json_round_trips() {
        let m = RepoMetrics {
            rust_files: 3,
            code_lines: 100,
            public_items: 10,
            documented_items: 8,
            inline_allows: 0,
            test_functions: 5,
            workspace_members: 36,
            unwrap_count: 7,
            unsafe_count: 1,
            from_raw_count: 2,
            public_ir_fields: 4,
            hash_map_hot_sites: 3,
        };
        let v = m.to_json();
        assert_eq!(v["inline_allows"], serde_json::json!(0));
        assert_eq!(v["public_IR_fields"], serde_json::json!(4));
        assert_eq!(v["HashMap_hot_sites"], serde_json::json!(3));
        let back = RepoMetrics::from_json(&v).expect("round trip");
        assert_eq!(back, m);
    }

    #[test]
    fn from_json_rejects_the_old_seven_key_shape() {
        // A baseline written before the M0.6 expansion must fail loudly at
        // load time, not silently parse as zeros — the ratchet would
        // otherwise compare real counts against a fiction.
        let old = serde_json::json!({
            "rust_files": 3, "code_lines": 100, "public_items": 10,
            "documented_items": 8, "inline_allows": 0, "test_functions": 5,
            "workspace_members": 36,
        });
        assert!(
            RepoMetrics::from_json(&old).is_err(),
            "the seven-key pre-expansion baseline shape must not parse"
        );
    }

    // ------------------------------------------------------------------
    // Ratchet
    // ------------------------------------------------------------------

    #[test]
    fn ratchet_accepts_improvements_and_equal_values() {
        let base = full_metrics_fixture();
        let mut better = base;
        better.rust_files += 1;
        better.code_lines += 100;
        better.public_items += 1;
        better.documented_items += 5;
        better.test_functions += 5;
        better.unwrap_count = base.unwrap_count.saturating_sub(1);
        better.unsafe_count = base.unsafe_count.saturating_sub(1);
        better.from_raw_count = base.from_raw_count.saturating_sub(1);
        better.public_ir_fields = base.public_ir_fields.saturating_sub(1);
        better.hash_map_hot_sites = base.hash_map_hot_sites.saturating_sub(1);
        assert_eq!(Ratchet::check(&better, &base), [] as [Regression; 0]);
    }

    /// A representative non-zero metrics fixture for the ratchet tests.
    fn full_metrics_fixture() -> RepoMetrics {
        RepoMetrics {
            rust_files: 10,
            code_lines: 1000,
            public_items: 100,
            documented_items: 90,
            inline_allows: 0,
            test_functions: 50,
            workspace_members: 36,
            unwrap_count: 20,
            unsafe_count: 4,
            from_raw_count: 8,
            public_ir_fields: 6,
            hash_map_hot_sites: 12,
        }
    }

    #[test]
    fn ratchet_flags_lower_is_better_regression() {
        let base = full_metrics_fixture();
        let worse = RepoMetrics {
            inline_allows: 1,
            ..base
        };
        let regressions = Ratchet::check(&worse, &base);
        assert_eq!(regressions.len(), 1);
        assert_eq!(regressions[0].metric, "inline_allows");
        assert_eq!(regressions[0].baseline, 0);
        assert_eq!(regressions[0].current, 1);
    }

    #[test]
    fn ratchet_flags_higher_is_better_regression() {
        let base = full_metrics_fixture();
        let worse = RepoMetrics {
            code_lines: 900,
            test_functions: 40,
            ..base
        };
        let regressions = Ratchet::check(&worse, &base);
        assert_eq!(regressions.len(), 2);
        let names: Vec<&str> = regressions.iter().map(|r| r.metric).collect();
        assert!(names.contains(&"code_lines"));
        assert!(names.contains(&"test_functions"));
    }

    #[test]
    fn ratchet_flags_every_new_lower_is_better_metric() {
        // Each of the five M0.6-expansion counters must fail the ratchet
        // when it increases — that is the "must-not-increase" contract.
        let base = full_metrics_fixture();
        let cases: [(&str, fn(&mut RepoMetrics)); 5] = [
            ("unwrap_count", |m| m.unwrap_count += 1),
            ("unsafe_count", |m| m.unsafe_count += 1),
            ("from_raw_count", |m| m.from_raw_count += 1),
            ("public_IR_fields", |m| m.public_ir_fields += 1),
            ("HashMap_hot_sites", |m| m.hash_map_hot_sites += 1),
        ];
        for (metric, bump) in cases {
            let mut worse = base;
            bump(&mut worse);
            let regressions = Ratchet::check(&worse, &base);
            assert_eq!(regressions.len(), 1, "{metric} must be ratcheted");
            assert_eq!(regressions[0].metric, metric);
        }
    }

    #[test]
    fn ratchet_allows_workspace_members_to_grow_or_shrink() {
        // Members is informational: neither direction is a regression.
        let base = full_metrics_fixture();
        let grown = RepoMetrics {
            workspace_members: base.workspace_members + 1,
            ..base
        };
        let shrunk = RepoMetrics {
            workspace_members: base.workspace_members - 1,
            ..base
        };
        assert_eq!(Ratchet::check(&grown, &base), [] as [Regression; 0]);
        assert_eq!(Ratchet::check(&shrunk, &base), [] as [Regression; 0]);
    }

    // ------------------------------------------------------------------
    // scan_tree on a synthetic tree
    // ------------------------------------------------------------------

    #[test]
    fn scan_tree_measures_a_synthetic_workspace() {
        let root = std::env::temp_dir().join(format!("glyim-metrics-test-{}", std::process::id()));
        let src_a = root.join("src");
        std::fs::create_dir_all(&src_a).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"fake\"\n").unwrap();
        std::fs::write(
            src_a.join("lib.rs"),
            "//! Crate doc.\n/// Item doc.\npub fn a() -> u8 { 1 }\n#[test]\nfn t() {}\n",
        )
        .unwrap();
        // A non-rust file and a target/ dir must be skipped.
        std::fs::write(root.join("notes.md"), "pub fn not_rust() {}\n").unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(
            root.join("target").join("junk.rs"),
            "#[allow(dead_code)]\nfn junk() {}\n",
        )
        .unwrap();

        let m = scan_tree(&root);
        assert_eq!(m.rust_files, 1);
        assert_eq!(m.public_items, 1);
        assert_eq!(m.documented_items, 1);
        assert_eq!(m.test_functions, 1);
        assert_eq!(m.inline_allows, 0);
        assert_eq!(m.unwrap_count, 0);
        assert_eq!(m.unsafe_count, 0);
        assert_eq!(m.from_raw_count, 0);
        assert_eq!(m.public_ir_fields, 0);
        assert_eq!(m.hash_map_hot_sites, 0);

        std::fs::remove_dir_all(&root).ok();
    }

    // ------------------------------------------------------------------
    // strip_test_regions — the non-test counters' foundation
    // ------------------------------------------------------------------

    #[test]
    fn test_regions_strip_cfg_test_mods_and_test_fns() {
        let src = concat!(
            "pub fn prod() { let x = Option::<u8>::None.unwrap(); }\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn t() { let y = x.unwrap(); }\n",
            "}\n",
            "#[test]\n",
            "fn t2() { assert_eq!(a.expect(\"x\"), 1); }\n",
            "pub fn prod2() { y.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 2);
    }

    #[test]
    fn test_regions_handle_multiline_signatures_and_strings() {
        // A fn whose signature spans lines must still close its region at
        // the right brace, and braces inside string literals must not
        // unbalance the tracking.
        let src = concat!(
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn t(\n",
            "        a: u8,\n",
            "    ) {\n",
            "        let s = \"}{ weird {\";\n",
            "        a.unwrap();\n",
            "    }\n",
            "}\n",
            "pub fn after() { b.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 1);
    }

    #[test]
    fn test_regions_keep_code_after_the_skipped_region() {
        // The classic strip bug: everything after `mod tests` silently
        // dropped, under-counting production code. The region must end
        // exactly at its closing brace.
        let src = concat!(
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn a() { x.unwrap(); }\n",
            "}\n",
            "pub struct S { pub f: u8 }\n",
            "pub fn b() { y.unwrap(); }\n",
            "pub fn c() { z.expect(\"m\"); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 2);
        assert_eq!(count_public_fields(src), 1);
    }

    #[test]
    fn bodyless_cfg_test_mod_declaration_is_dropped_alone() {
        let src = "#[cfg(test)]\nmod tests;\npub fn prod() { x.unwrap(); }\n";
        assert_eq!(count_unwrap_calls(src), 1);
    }

    #[test]
    fn cfg_test_visibility_qualified_items_are_stripped() {
        let src = concat!(
            "#[cfg(test)]\n",
            "pub(crate) fn helper() { x.unwrap(); }\n",
            "#[cfg(test)]\n",
            "pub(super) const fn other() { y.unwrap(); }\n",
            "pub(crate) fn prod() { z.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 1);
    }

    #[test]
    fn char_literal_quote_does_not_orphan_the_string_state() {
        let src = concat!(
            "fn prod(c: char) -> bool { c == '\"' || c == '/' }\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn t() { x.unwrap(); }\n",
            "}\n",
            "pub fn after() { y.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 1);
    }

    #[test]
    fn double_slash_inside_a_multiline_string_does_not_orphan_the_string_state() {
        let src = concat!(
            "const S: &str = \"a // \\\n",
            "    b\";\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn t() { x.unwrap(); }\n",
            "}\n",
            "pub fn prod() { y.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 1);
    }

    #[test]
    fn double_slash_inside_a_string_does_not_orphan_the_string_state() {
        let src = concat!(
            "const URL: &str = \"https://example.test//path\";\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn t() { x.unwrap(); }\n",
            "}\n",
            "pub fn prod() { y.unwrap(); }\n",
        );
        assert_eq!(count_unwrap_calls(src), 1);
    }

    // ------------------------------------------------------------------
    // count_unwrap_calls / count_unsafe_items / count_from_raw_calls
    // ------------------------------------------------------------------

    #[test]
    fn panic_calls_count_non_test_macros_only() {
        let src = concat!(
            "pub fn prod() { panic!(\"boom\"); }\n",
            "// panic!\"commented\"\n",
            "#[cfg(test)]\nmod tests { fn t() { panic!(\"test\"); } }\n",
        );
        assert_eq!(count_panic_calls(src), 1);
        assert_eq!(count_panic_calls("pub fn f() { panic!() }"), 1);
        assert_eq!(count_panic_calls("pub fn f() { is_panic!(x) }"), 0);
    }

    #[test]
    fn unwrap_calls_count_unwrap_and_expect_but_not_unwrap_or() {
        let src = concat!(
            "let a = x.unwrap();\n",
            "let b = y.unwrap_or(0);\n",
            "let c = z.expect(\"message\");\n",
            "fn helper() -> &str { \"nothing here\" }\n",
        );
        assert_eq!(count_unwrap_calls(src), 2);
    }

    #[test]
    fn unsafe_items_count_fn_impl_trait_block_not_prose() {
        let src = concat!(
            "unsafe fn raw() {}\n",
            "unsafe impl Send for T {}\n",
            "unsafe trait Marker {}\n",
            "let v = unsafe { *ptr };\n",
            "fn safe(x: bool) -> bool { x.is_unsafe() || unsafe_fn_marker() }\n",
            "// prose: unsafe code lives here\n",
        );
        assert_eq!(count_unsafe_items(src), 4);
    }

    #[test]
    fn from_raw_counts_exact_calls_not_from_raw_parts() {
        let src = concat!(
            "let p = Box::from_raw(raw);\n",
            "let q = Vec::from_raw_parts(p, 1, 1);\n",
            "fn from_raw_elsewhere() {}\n",
            "let r = from_raw(ptr2);\n",
            "let a = unsafe { Arc::from_raw(p) };\n",
            "let c = unsafe { Rc::from_raw(p) };\n",
            "let w = unsafe { Weak::from_raw(p) };\n",
            "// doc: Box::from_raw is dangerous\n",
        );
        // Only the bare compiler-ID constructor counts: the std
        // smart-pointer reclamation APIs and suffixed names are not CT-1
        // codemod sites (plan M3.1).
        assert_eq!(count_from_raw_calls(src), 1);
    }

    // ------------------------------------------------------------------
    // count_public_fields / count_hashmap_sites
    // ------------------------------------------------------------------

    #[test]
    fn public_fields_count_pub_fields_on_public_structs_only() {
        let src = concat!(
            "pub struct I {\n",
            "    pub visible: u8,\n",
            "    hidden: u8,\n",
            "    /// documented\n",
            "    pub other: Vec<u8>,\n",
            "}\n",
            "struct Private {\n",
            "    pub invisible: u8,\n",
            "}\n",
            "pub(crate) struct Q {\n",
            "    pub(crate) flagged: u8,\n",
            "}\n",
        );
        assert_eq!(count_public_fields(src), 3);
    }

    #[test]
    fn public_fields_handle_one_line_structs() {
        let src = "pub struct P { pub a: u8, b: u8 }\nfn main() {}\n";
        assert_eq!(count_public_fields(src), 1);
    }

    #[test]
    fn hashmap_sites_respect_word_boundaries() {
        let src = concat!(
            "use std::collections::HashMap;\n",
            "let m: HashMap<u8, u8> = HashMap::new();\n",
            "type Fast = FxHashMap<u8, u8>;\n",
            "fn take(m: &HashMap<u8, u8>) {}\n",
        );
        assert_eq!(count_hashmap_sites(src), 4);
    }

    // ------------------------------------------------------------------
    // M3.6 — UnsafeAllowlist loader / count_unsafe_outside_allowlist
    // ------------------------------------------------------------------

    fn write_tmp(name: &str, contents: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("glyim-metrics-m36-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn allowlist_loads_a_valid_registry() {
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/1\"\n\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"FFI boundary\"\n",
            "\n",
            "[[allow]]\n",
            "crate = \"glyim-codegen-llvm\"\n",
            "rationale = \"LLVM FFI shim\"\n",
        );
        let path = write_tmp("valid.toml", toml);
        let al = UnsafeAllowlist::load(&path).expect("valid allow-list parses");
        // allowed_crates is sorted (plan C6: deterministic).
        assert_eq!(
            al.allowed_crates(),
            vec!["glyim-codegen-llvm", "glyim-runtime"]
        );
        assert!(al.allows_crate("glyim-runtime"));
        assert!(al.allows_crate("glyim-codegen-llvm"));
        assert!(!al.allows_crate("glyim-mir"));
    }

    #[test]
    fn allowlist_rejects_a_missing_file() {
        let path = std::env::temp_dir().join("glyim-metrics-m36-nope-999.toml");
        let err = UnsafeAllowlist::load(&path).unwrap_err();
        assert!(
            err.contains("cannot read"),
            "missing-file error names the path: {err}"
        );
    }

    #[test]
    fn allowlist_rejects_a_wrong_schema_tag() {
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/0\"\n\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"x\"\n",
        );
        let path = write_tmp("wrong-schema.toml", toml);
        let err = UnsafeAllowlist::load(&path).unwrap_err();
        assert!(
            err.contains("schema tag") && err.contains(UNSAFE_ALLOWLIST_SCHEMA),
            "wrong-schema error names the pinned schema: {err}",
        );
    }

    #[test]
    fn allowlist_rejects_an_empty_crate_name() {
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/1\"\n\n",
            "[[allow]]\n",
            "crate = \"\"\n",
            "rationale = \"x\"\n",
        );
        let path = write_tmp("empty-crate.toml", toml);
        let err = UnsafeAllowlist::load(&path).unwrap_err();
        assert!(
            err.contains("empty"),
            "empty-crate error is explicit: {err}"
        );
    }

    #[test]
    fn allowlist_rejects_a_missing_rationale() {
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/1\"\n\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"\"\n",
        );
        let path = write_tmp("no-rationale.toml", toml);
        let err = UnsafeAllowlist::load(&path).unwrap_err();
        assert!(
            err.contains("rationale") && err.contains("C9"),
            "missing-rationale error cites plan C9: {err}",
        );
    }

    #[test]
    fn allowlist_rejects_a_duplicate_crate() {
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/1\"\n\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"first\"\n",
            "\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"second\"\n",
        );
        let path = write_tmp("dup.toml", toml);
        let err = UnsafeAllowlist::load(&path).unwrap_err();
        assert!(err.contains("twice"), "duplicate error is explicit: {err}");
    }

    #[test]
    fn allowlist_rejects_an_unknown_field() {
        // deny_unknown_fields: a typo'd key fails at load, not silently.
        let toml = concat!(
            "schema = \"glyim.unsafe-allowlist/1\"\n\n",
            "[[allow]]\n",
            "crate = \"glyim-runtime\"\n",
            "rationale = \"x\"\n",
            "reasoanle = \"typo\"\n",
        );
        let path = write_tmp("unknown-field.toml", toml);
        assert!(UnsafeAllowlist::load(&path).is_err());
    }

    #[test]
    fn line_contains_word_respects_word_boundaries() {
        assert!(line_contains_word("let v = unsafe { *ptr };", "unsafe {"));
        assert!(line_contains_word("unsafe fn raw() {}", "unsafe fn"));
        assert!(line_contains_word(
            "unsafe impl Send for T {}",
            "unsafe impl"
        ));
        assert!(!line_contains_word("if is_unsafe {", "unsafe {"));
        assert!(!line_contains_word("let unsafe_block = 1;", "unsafe {"));
        assert!(!line_contains_word("notunsafe {", "unsafe {"));
    }

    #[test]
    fn strip_string_literals_removes_unsafe_keywords_inside_strings() {
        // The keyword array in count_unsafe_items must not be counted as
        // production `unsafe` — strip_string_literals empties the string
        // bodies so the ratchet sees no `unsafe {` there.
        let src = r#"    ["unsafe fn", "unsafe impl", "unsafe trait", "unsafe {"]
fn real() { unsafe { *ptr }; }
"#;
        let stripped = strip_string_literals(src);
        // The string-literal `unsafe {` is gone; the real block stays.
        assert!(!stripped.contains(r#""unsafe {""#));
        assert!(stripped.contains("fn real() { unsafe {"));
    }

    #[test]
    fn strip_string_literals_handles_escaped_quotes() {
        let src = r#"let s = "he said \"unsafe {\" aloud";
unsafe { real() };
"#;
        let stripped = strip_string_literals(src);
        // The escaped `\"unsafe {\"` inside the string is consumed; the
        // closing `\"` correctly ends the string so the real block on
        // the next line survives.
        assert!(stripped.contains("unsafe { real() }"));
        assert!(!stripped.contains(r#""he said"#));
    }
}
