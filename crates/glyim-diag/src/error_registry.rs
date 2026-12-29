//! CT-5 error-code registry (plan §6 M3.3 / §5.2).
//!
//! The source of truth for every diagnostic code glyim can emit is the
//! TOML file [`codes`](../errors/codes.toml), compiled into the binary with
//! [`include_str!`] and parsed once into a sorted, deduplicated table. A
//! code is constructable only through
//! [`ErrorCode::from_registered`](crate::ErrorCode::from_registered), which
//! looks it up here; the `DoD` "ad-hoc `ErrorCode{..}` construction
//! forbidden" is realized by `ErrorCode` being `#[non_exhaustive]`
//! (compile-time enforcement: external crates cannot use a struct literal)
//! and by `from_registered` panicking for any `(category, number)` not
//! listed here (runtime enforcement for the one internal chokepoint).
//!
//! [`ErrorCode::explain`](crate::ErrorCode::explain) and
//! [`explain_code`] return each entry's `explanation` — the `--explain <code>`
//! surface.
//!
//! Determinism (plan §3.5): the table is parsed once into a `Vec` and
//! iterated in insertion order, and [`registry_entries`] asserts that order
//! is sorted by `(category, number)` so consumers never depend on a hash
//! map's iteration order.

use crate::{ErrorCategory, ErrorCode};
use std::sync::OnceLock;

/// One registered error-code entry.
///
/// `code` is the typed `(category, number)` pair; `title` is the short
/// human label; `explanation` is the long-form `--explain` text. Both
/// strings live for the program's lifetime because the owning [`Vec`] is
/// held in a [`OnceLock`], so [`ErrorCode::explain`] can return `&'static
/// str` without leaking.
#[derive(Debug, Clone)]
pub struct ErrorCodeEntry {
    /// The typed code this entry describes.
    pub code: ErrorCode,
    /// Short human label, e.g. `"non-exhaustive match"`.
    pub title: String,
    /// Long-form explanation printed by `--explain <code>`.
    pub explanation: String,
}

/// The compiled-in registry text (`crates/glyim-diag/errors/codes.toml`).
const CODES_TOML: &str = include_str!("../errors/codes.toml");

static REGISTRY: OnceLock<Vec<ErrorCodeEntry>> = OnceLock::new();

/// The parsed registry, built once from [`CODES_TOML`] and reused for every
/// lookup. The `Vec` is held in a [`OnceLock`], so the returned slice and the
/// `&str`s borrowed from it are `&'static`.
fn registry() -> &'static [ErrorCodeEntry] {
    // INVARIANT: `codes.toml` is compiled into the binary via `include_str!`
    // and validated by the registry tests; a parse failure means the shipped
    // table is malformed, so failing loudly beats serving a partial registry
    // (listed in ledger/panic-allowlist.toml).
    REGISTRY
        .get_or_init(|| parse_registry(CODES_TOML).unwrap_or_else(|message| panic!("{message}")))
}

/// Parse the registry TOML into a sorted `Vec<ErrorCodeEntry>`.
///
/// Returns an error naming the offending field on malformed `codes.toml` (a
/// developer error in a file shipped with the compiler, caught the first time
/// any diagnostic is constructed in CI). The compiled-in [`registry`] turns
/// that error into its single invariant panic at the parse boundary.
fn parse_registry(text: &str) -> Result<Vec<ErrorCodeEntry>, String> {
    let root: toml::Value =
        toml::from_str(text).map_err(|err| format!("errors/codes.toml must parse: {err}"))?;
    let codes = root
        .get("code")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| "errors/codes.toml must contain a [[code]] table array".to_string())?;
    let mut entries: Vec<ErrorCodeEntry> = Vec::with_capacity(codes.len());
    for entry in codes {
        let category = entry
            .get("category")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| "each [[code]] entry needs a string `category`".to_string())?;
        let number = entry
            .get("number")
            .and_then(toml::Value::as_integer)
            .ok_or_else(|| "each [[code]] entry needs an integer `number`".to_string())?;
        let title = entry
            .get("title")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| "each [[code]] entry needs a string `title`".to_string())?;
        let explanation = entry
            .get("explanation")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| "each [[code]] entry needs a string `explanation`".to_string())?;
        let category = ErrorCategory::from_str(category)
            .ok_or_else(|| format!("errors/codes.toml: unknown category `{category}`"))?;
        let number = u16::try_from(number)
            .map_err(|_| format!("errors/codes.toml: number {number} out of u16 range"))?;
        entries.push(ErrorCodeEntry {
            code: ErrorCode { category, number },
            title: title.to_owned(),
            explanation: explanation.to_owned(),
        });
    }
    // Determinism (plan §3.5): keep the table sorted by (category, number).
    entries.sort_by(|a, b| {
        (a.code.category as u8)
            .cmp(&(b.code.category as u8))
            .then(a.code.number.cmp(&b.code.number))
    });
    let mut deduped: Vec<ErrorCodeEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(prev) = deduped.last() {
            if prev.code.category == entry.code.category && prev.code.number == entry.code.number {
                return Err(format!(
                    "errors/codes.toml: duplicate code {}{:04}",
                    prev.code.category.as_letter(),
                    prev.code.number,
                ));
            }
        }
        deduped.push(entry);
    }
    Ok(deduped)
}

/// Look up a registered entry by `(category, number)`.
///
/// Returns `None` for an unregistered code — the value
/// [`ErrorCode::from_registered`](crate::ErrorCode::from_registered) uses to
/// decide whether to panic, and [`ErrorCode::explain`](crate::ErrorCode::explain)
/// reads to fetch the explanation.
pub(crate) fn lookup(category: ErrorCategory, number: u16) -> Option<&'static ErrorCodeEntry> {
    registry()
        .iter()
        .find(|e| e.code.category == category && e.code.number == number)
}

/// Construct-check: `Ok(())` if the code is registered, `Err(())` if not.
///
/// Separated from
/// [`ErrorCode::from_registered`](crate::ErrorCode::from_registered) so the
/// panic message is formatted once, at the call site, with the offending
/// code.
pub(crate) fn is_registered(category: ErrorCategory, number: u16) -> bool {
    lookup(category, number).is_some()
}

/// Every registered entry, in sorted `(category, number)` order.
///
/// Exposed for the M3.3 completeness test (every emitted code must appear)
/// and for future renderers that list all codes.
#[must_use]
pub fn registry_entries() -> &'static [ErrorCodeEntry] {
    registry()
}

/// The `--explain <code>` surface: parse a display-form code string
/// (`"T0060"`, `"E0001"`, …) and return its registered explanation, or
/// `None` if the string is not a registered code.
///
/// The display form is [`ErrorCode`](crate::ErrorCode)'s `Display` spelling:
/// one category letter (`E`/`P`/`N`/`T`/`L`/`B`/`C`/`I`/`X`) followed by a
/// zero-padded four-digit number. Unknown letters, non-numeric tails, and
/// registered-looking strings whose `(category, number)` is not in the
/// registry all return `None` rather than panicking — `--explain` is a
/// user-facing CLI surface and must reject typos gracefully.
#[must_use]
pub fn explain_code(code_str: &str) -> Option<&'static str> {
    let (category, n) = parse_display_form(code_str)?;
    lookup(category, n).map(|e| e.explanation.as_str())
}

/// The full-entry `--explain <code>` lookup: parse a display-form code
/// string and return the whole registered [`ErrorCodeEntry`] — title and
/// explanation together — or `None` if the string is not a registered code.
///
/// [`explain_code`] answers "why is this an error"; this answers
/// "`T0050` is: *non-exhaustive match*, and here is the long-form
/// explanation", which is what the CLI flag prints. The parse and rejection
/// semantics are identical to [`explain_code`].
#[must_use]
pub fn explain_entry(code_str: &str) -> Option<&'static ErrorCodeEntry> {
    let (category, n) = parse_display_form(code_str)?;
    lookup(category, n)
}

/// Parse a display-form code string into its `(category, number)` pair.
///
/// Shared by [`explain_code`] and [`explain_entry`]; see those for the
/// accepted grammar and the no-panic rejection contract.
fn parse_display_form(code_str: &str) -> Option<(ErrorCategory, u16)> {
    let mut chars = code_str.chars();
    let letter = chars.next()?;
    let rest = chars.as_str();
    let category = ErrorCategory::from_letter(letter)?;
    let trimmed = rest.trim_start_matches('0');
    let n = if trimmed.is_empty() {
        // The tail was all zeros (`"T0000"`, `"T0"`) and the zero-trim
        // consumed every digit: the number is 0. An EMPTY tail (`"T"`) is
        // not a number at all and stays rejected.
        if rest.is_empty() {
            return None;
        }
        0
    } else {
        trimmed.parse::<u16>().ok()?
    };
    Some((category, n))
}
