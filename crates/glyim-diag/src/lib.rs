//! Diagnostic types and error reporting built on `miette`.

pub use glyim_span::{MultiSpan, Span};
pub use miette::{Diagnostic as MietteDiagnostic, Report, Severity, SourceSpan};

pub mod error_registry;
pub mod ice;
pub mod quality;
pub mod renderer;

pub use self::error_registry::{ErrorCodeEntry, explain_code, registry_entries};
pub use self::ice::{
    REPO_URL, ReproBundle, format_ice_report, install_ice_handler, install_ice_handler_with,
    set_last_repro_bundle,
};
pub use self::quality::{
    DiagnosticsQualityReport, run_diagnostics_quality_probe, validate_diagnostic_spans,
};
pub use self::renderer::{DiagnosticRenderer, HumanDiagnosticRenderer, JsonDiagnosticRenderer};

use std::fmt;
use std::sync::Arc;

/// Declared shape of an enum variant, used to carry structured
/// non-exhaustive-match data from `glyim-typeck` to the LSP code action
/// (plan §5.2 / §5.1) so the quick-fix can synthesize an arity-correct arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariantShape {
    /// `Variant` — no associated data.
    Unit,
    /// `Variant(a, b)` — `n` positional fields.
    Tuple(usize),
    /// `Variant { x, y }` — named fields.
    Struct(Vec<String>),
}

/// Typed, machine-readable side-data attached to a [`GlyimDiagnostic`],
/// as an alternative to re-parsing the prose `message` (plan §5.2).
#[derive(Clone, Debug)]
pub enum StructuredDiagnosticData {
    /// A `non-exhaustive match` diagnostic carrying each missing variant's
    /// name and shape so the LSP can synthesize compiling match arms.
    MissingMatchVariants(Vec<(String, VariantShape)>),
}

type EmitCallback = Box<dyn FnMut(&GlyimDiagnostic)>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// `ErrorCode`.
///
/// Constructable only through [`ErrorCode::from_registered`], which looks
/// the code up in [`error_registry`] (`errors/codes.toml`) and panics for an
/// unregistered `(category, number)`. The struct is `#[non_exhaustive]`, so
/// external crates cannot build an `ErrorCode` with a struct literal (M3.3
/// `DoD`: "ad-hoc `ErrorCode{..}` construction forbidden") — the registry is
/// the single source of truth, and `--explain <code>` reads the same table.
/// The fields stay `pub` so consumers can read `.category` / `.number`
/// (pattern matching, equality assertions); only *construction* is
/// restricted.
#[non_exhaustive]
pub struct ErrorCode {
    /// `Struct`.
    pub category: ErrorCategory,
    /// `Struct`.
    pub number: u16,
}

impl ErrorCode {
    /// Construct an `ErrorCode` from a `(category, number)` pair, checking
    /// the registry (`errors/codes.toml`). Panics if the pair is not a
    /// registered code — introducing a new diagnostic code without
    /// registering it is a caught programming error, not a silent ad-hoc
    /// code (M3.3 `DoD`). This is a violated-invariant exit, not a user-facing
    /// one: every `(category, number)` here is a compile-time literal in the
    /// compiler, never user input.
    ///
    /// [`ErrorCode::explain`] reads the same registry, so a code constructed
    /// here always has an `--explain` entry.
    #[must_use]
    pub fn from_registered(category: ErrorCategory, number: u16) -> Self {
        assert!(
            crate::error_registry::is_registered(category, number),
            "error code {}{:04} is not registered; add it to \
             crates/glyim-diag/errors/codes.toml before constructing a \
             diagnostic with it (M3.3 DoD: ad-hoc ErrorCode construction forbidden)",
            category.as_letter(),
            number,
        );
        Self { category, number }
    }

    /// The `--explain` text for this code, read from the registry
    /// (`errors/codes.toml`). Every code constructable through
    /// [`from_registered`](Self::from_registered) is registered, so this
    /// returns the entry's non-empty explanation; an unregistered code
    /// falls back to a fixed placeholder instead of panicking.
    #[must_use]
    pub fn explain(&self) -> &'static str {
        match crate::error_registry::lookup(self.category, self.number) {
            Some(entry) => entry.explanation.as_str(),
            None => "unregistered error code",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// `ErrorCategory`.
pub enum ErrorCategory {
    /// `Variant`.
    Lex,
    /// `Variant`.
    Parse,
    /// `Variant`.
    NameResolution,
    /// `Variant`.
    Type,
    /// `Variant`.
    Lifetime,
    /// `Variant`.
    Borrow,
    /// `Variant`.
    Comptime,
    /// `Variant`.
    Io,
    /// `Variant`.
    Internal,
}

impl ErrorCategory {
    /// The variant name as a string (`"Lex"`, `"Type"`, …), the form used in
    /// `errors/codes.toml`'s `category` field. Round-trips with [`from_str`].
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lex => "Lex",
            Self::Parse => "Parse",
            Self::NameResolution => "NameResolution",
            Self::Type => "Type",
            Self::Lifetime => "Lifetime",
            Self::Borrow => "Borrow",
            Self::Comptime => "Comptime",
            Self::Io => "Io",
            Self::Internal => "Internal",
        }
    }

    /// Parse a variant-name string back into an [`ErrorCategory`]. Returns
    /// `None` for an unknown name rather than panicking — the registry
    /// parser panics with a clearer message at the call site.
    #[must_use]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "Lex" => Some(Self::Lex),
            "Parse" => Some(Self::Parse),
            "NameResolution" => Some(Self::NameResolution),
            "Type" => Some(Self::Type),
            "Lifetime" => Some(Self::Lifetime),
            "Borrow" => Some(Self::Borrow),
            "Comptime" => Some(Self::Comptime),
            "Io" => Some(Self::Io),
            "Internal" => Some(Self::Internal),
            _ => None,
        }
    }

    /// The single-letter prefix used in [`ErrorCode`]'s `Display` form
    /// (`E`/`P`/`N`/`T`/`L`/`B`/`C`/`I`/`X`). Round-trips with
    /// [`from_letter`]; the `--explain` parser uses the pair to read a code
    /// string like `"T0060"`.
    #[must_use]
    pub fn as_letter(&self) -> char {
        match self {
            Self::Lex => 'E',
            Self::Parse => 'P',
            Self::NameResolution => 'N',
            Self::Type => 'T',
            Self::Lifetime => 'L',
            Self::Borrow => 'B',
            Self::Comptime => 'C',
            Self::Io => 'I',
            Self::Internal => 'X',
        }
    }

    /// Parse a display-form prefix letter back into an [`ErrorCategory`].
    /// Returns `None` for an unknown letter (the `--explain` surface rejects
    /// typos gracefully).
    #[must_use]
    pub fn from_letter(letter: char) -> Option<Self> {
        match letter {
            'E' => Some(Self::Lex),
            'P' => Some(Self::Parse),
            'N' => Some(Self::NameResolution),
            'T' => Some(Self::Type),
            'L' => Some(Self::Lifetime),
            'B' => Some(Self::Borrow),
            'C' => Some(Self::Comptime),
            'I' => Some(Self::Io),
            'X' => Some(Self::Internal),
            _ => None,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cat = match self.category {
            ErrorCategory::Lex => "E",
            ErrorCategory::Parse => "P",
            ErrorCategory::NameResolution => "N",
            ErrorCategory::Type => "T",
            ErrorCategory::Lifetime => "L",
            ErrorCategory::Borrow => "B",
            ErrorCategory::Comptime => "C",
            ErrorCategory::Io => "I",
            ErrorCategory::Internal => "X",
        };
        write!(f, "{}{:04}", cat, self.number)
    }
}

#[derive(Clone, Debug)]
/// `GlyimDiagnostic`.
pub struct GlyimDiagnostic {
    /// `Struct`.
    pub code: ErrorCode,
    /// `Struct`.
    pub severity: DiagSeverity,
    /// `Struct`.
    pub message: String,
    /// `Struct`.
    pub span: MultiSpan,
    /// `Struct`.
    pub sub_diagnostics: Vec<SubDiagnostic>,
    /// `Struct`.
    pub suggestions: Vec<Suggestion>,
    /// `Struct`.
    pub source_code: Option<Arc<str>>,
    /// Typed, machine-readable side-data (plan §5.2). Optional so diagnostics
    /// constructed without it remain valid; consumers fall back to parsing the
    /// prose `message` when this is `None`.
    pub structured: Option<StructuredDiagnosticData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
/// `DiagSeverity`.
pub enum DiagSeverity {
    /// `Variant`.
    Error,
    /// `Variant`.
    Warning,
    /// `Variant`.
    Note,
    /// `Variant`.
    Help,
}

impl From<DiagSeverity> for miette::Severity {
    fn from(s: DiagSeverity) -> Self {
        match s {
            DiagSeverity::Error => miette::Severity::Error,
            DiagSeverity::Warning => miette::Severity::Warning,
            DiagSeverity::Note | DiagSeverity::Help => miette::Severity::Advice,
        }
    }
}

#[derive(Clone, Debug)]
/// `SubDiagnostic`.
pub struct SubDiagnostic {
    /// `Struct`.
    pub severity: DiagSeverity,
    /// `Struct`.
    pub message: String,
    /// `Struct`.
    pub span: Option<MultiSpan>,
}

#[derive(Clone, Debug)]
/// `Suggestion`.
pub struct Suggestion {
    /// `Struct`.
    pub message: String,
    #[doc = "field"]
    pub replacements: Vec<(Span, String)>,
    /// `Struct`.
    pub applicability: Applicability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// `Applicability`.
pub enum Applicability {
    /// `Variant`.
    MachineApplicable,
    /// `Variant`.
    MaybeIncorrect,
    /// `Variant`.
    HasPlaceholders,
    /// `Variant`.
    Unspecified,
}

impl fmt::Display for GlyimDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Script 123: include the primary span's byte range so the human
        // format can be post-processed to recover file:line. Without this,
        // every error was just `[CODE] message` with no location — making
        // it impossible to tell which of 28 concatenated stdlib modules
        // produced the error.
        let r = self.span.primary.byte_range();
        write!(
            f,
            "[{}] {} @{}..{}",
            self.code, self.message, r.start, r.end
        )
    }
}

impl std::error::Error for GlyimDiagnostic {}

impl MietteDiagnostic for GlyimDiagnostic {
    fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        Some(Box::new(self.code))
    }
    fn severity(&self) -> Option<miette::Severity> {
        Some(self.severity.into())
    }
    fn labels(&self) -> Option<Box<dyn Iterator<Item = miette::LabeledSpan> + '_>> {
        let primary = miette::LabeledSpan::new_with_span(
            Some(self.message.clone()),
            SourceSpan::from(self.span.primary),
        );
        let secondary: Vec<miette::LabeledSpan> = self
            .span
            .secondary
            .iter()
            .map(|(span, label)| {
                miette::LabeledSpan::new_with_span(Some(label.clone()), SourceSpan::from(*span))
            })
            .collect();
        let all: Vec<_> = std::iter::once(primary).chain(secondary).collect();
        Some(Box::new(all.into_iter()))
    }
    fn source_code(&self) -> Option<&dyn miette::SourceCode> {
        self.source_code
            .as_ref()
            .map(|arc| arc as &dyn miette::SourceCode)
    }
    fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        // T199-PATCHED [DIAG-2]: render *all* suggestions, not just the
        // first. Multi-step quick-fix hints were previously hidden behind
        // `suggestions.first()`.
        if self.suggestions.is_empty() {
            return None;
        }
        let joined = self
            .suggestions
            .iter()
            .map(|s| s.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Some(Box::new(joined) as Box<dyn fmt::Display>)
    }
}

/// The deterministic comparison key for a [`GlyimDiagnostic`] (RG-06 / M6.5).
///
/// Orders diagnostics by `(file, span lo, code, severity, message)` so a
/// cached query run emits byte-identical diagnostics to a fresh run
/// regardless of the order a pass produced them. Borrows the `message` so
/// sorting never allocates. Constructed only by
/// [`GlyimDiagnostic::sort_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiagnosticSortKey<'a> {
    /// The primary span's file (`FileId(u32::MAX)` for `Span::DUMMY`, which
    /// sorts span-less diagnostics last).
    file: glyim_span::FileId,
    /// The primary span's low byte offset.
    lo: glyim_span::ByteIdx,
    /// The diagnostic's error code.
    code: ErrorCode,
    /// The diagnostic's severity.
    severity: DiagSeverity,
    /// The diagnostic's prose message (the final tiebreaker).
    message: &'a str,
}

/// Sort `diags` in place by each diagnostic's [`GlyimDiagnostic::sort_key`]
/// (RG-06: stable, deterministic diagnostic ordering). The sort is *stable* —
/// equal-key diagnostics keep their relative order — so a pass that emits
/// several diagnostics at the same span/code still produces a deterministic
/// sequence. The M6.5 query accumulator calls this before caching and on
/// replay, so a cached run prints identical diagnostics to a fresh run.
pub fn sort_diagnostics(diags: &mut [GlyimDiagnostic]) {
    diags.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
}

impl GlyimDiagnostic {
    /// new.
    pub fn new(
        code: ErrorCode,
        severity: DiagSeverity,
        message: impl Into<String>,
        span: MultiSpan,
    ) -> Self {
        Self {
            code,
            severity,
            message: message.into(),
            span,
            sub_diagnostics: Vec::new(),
            suggestions: Vec::new(),
            source_code: None,
            structured: None,
        }
    }

    /// `with_source_code`.
    #[must_use]
    pub fn with_source_code(mut self, source: Arc<str>) -> Self {
        self.source_code = Some(source);
        self
    }

    /// The deterministic order key for this diagnostic (RG-06 / M6.5): see
    /// [`DiagnosticSortKey`]. Used by [`sort_diagnostics`] so the query
    /// accumulator can replay cached diagnostics in stable order.
    #[must_use]
    pub fn sort_key(&self) -> DiagnosticSortKey<'_> {
        DiagnosticSortKey {
            file: self.span.primary.file(),
            lo: self.span.primary.lo(),
            code: self.code,
            severity: self.severity,
            message: &self.message,
        }
    }

    /// `lex_error`.
    pub fn lex_error(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Lex, 1),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(span),
        )
    }
    /// `parse_error`.
    pub fn parse_error(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Parse, 1),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(span),
        )
    }
    /// `type_error`.
    pub fn type_error(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Type, 1),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(span),
        )
    }

    /// Emit when a `match` over an enum fails to cover every variant.
    /// `missing` lists the uncovered variant names; the LSP surfaces a
    /// "Add missing match arm(s)" code action (plan §22.1).
    /// Emit when a `match` is missing arms for some enum variants. The
    /// `shapes` carry each missing variant's name + declared style so the LSP
    /// code action can synthesize an arity-correct arm without re-parsing the
    /// prose `message` (plan §5.2). `missing` is retained for the human-facing
    /// message and for diagnostics consumers that don't read structured data.
    #[must_use]
    pub fn non_exhaustive_match(
        span: Span,
        missing: &[String],
        shapes: &[(String, VariantShape)],
    ) -> Self {
        let list = missing
            .iter()
            .map(|v| format!("`{v}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut diag = Self::new(
            ErrorCode::from_registered(ErrorCategory::Type, 50),
            DiagSeverity::Error,
            format!("non-exhaustive match: missing variants {list}"),
            MultiSpan::from_span(span),
        );
        diag.structured = Some(StructuredDiagnosticData::MissingMatchVariants(
            shapes.to_vec(),
        ));
        diag
    }

    /// Emit when a method/operation requires a trait the receiver type does
    /// not implement. `trait_name`/`type_name` drive the "Generate impl" code
    /// action (plan §22.1).
    pub fn trait_not_implemented(
        span: Span,
        trait_name: impl Into<String>,
        type_name: impl Into<String>,
    ) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Type, 51),
            DiagSeverity::Error,
            format!(
                "trait `{}` is not implemented for `{}`",
                trait_name.into(),
                type_name.into()
            ),
            MultiSpan::from_span(span),
        )
    }
    /// `borrow_error`.
    pub fn borrow_error(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Borrow, 1),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(span),
        )
    }
    /// `internal_error`.
    pub fn internal_error(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Internal, 0),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(Span::DUMMY),
        )
    }
    /// Create a warning-severity diagnostic. Used by `-W`-style lints
    /// (§3.5.30). Severity `Warning` — the compiler continues past it.
    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Internal, 0),
            DiagSeverity::Warning,
            message,
            MultiSpan::from_span(span),
        )
    }

    /// `macro_error`.
    pub fn macro_error(span: Span, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::from_registered(ErrorCategory::Comptime, 1),
            DiagSeverity::Error,
            message,
            MultiSpan::from_span(span),
        )
    }

    /// `with_sub`.
    #[must_use]
    pub fn with_sub(mut self, sub: SubDiagnostic) -> Self {
        self.sub_diagnostics.push(sub);
        self
    }
    /// `with_suggestion`.
    #[must_use]
    pub fn with_suggestion(mut self, sug: Suggestion) -> Self {
        self.suggestions.push(sug);
        self
    }
    /// `is_error`.
    #[must_use]
    pub fn is_error(&self) -> bool {
        matches!(self.severity, DiagSeverity::Error)
    }

    /// Returns `true` when this diagnostic's severity is `Warning`
    /// (§3.5.30 item 4). Mirrors `is_error`; used by the compile-pass
    /// harness to assert `expect-warning:` / `forbid-warning:` directives.
    #[must_use]
    pub fn is_warning(&self) -> bool {
        matches!(self.severity, DiagSeverity::Warning)
    }
}

/// `CompResult`.
pub type CompResult<T> = Result<T, Vec<GlyimDiagnostic>>;

/// M3.3(a) — `ErrorGuaranteed` (plan §6 M3.3 / §5.2 CT-5).
///
/// An unforgeable proof token that an error-severity diagnostic was
/// emitted through a [`DiagSink`]. A function that emits a diagnostic
/// and indicates failure returns `ErrorGuaranteed` (or
/// `Result<_, ErrorGuaranteed>`) rather than `()` or `bool`, so
/// downstream phases (`glyim-typeck`, `glyim-lower`, `glyim-codegen`)
/// cannot silently drop the fact that an error was reported and cascade
/// into an ICE or wrong code: to construct a `Ty::Error` you must hold
/// one, to lower past a typeck error you must hold one, and the token's
/// mere existence is the proof.
///
/// The token is opaque: its only constructor lives on
/// [`DiagSink::emit`] and only fires when the emitted diagnostic
/// carries [`DiagSeverity::Error`]. Warnings, notes, and helps do NOT
/// mint a token — they are advisory and never indicate failure on
/// their own. Suppressed errors (past the [`DiagSink`] error limit) do
/// NOT mint a token either: the diagnostic was never reported to the
/// user, so downstream code must not believe an error was seen.
///
/// Patterned on rustc's `ErrorGuaranteed` (rustc-dev-guide ch. 25): a
/// zero-sized, `Send + Sync` phantom that flows through the pipeline as
/// a capability, not a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ErrorGuaranteed(());

impl ErrorGuaranteed {
    /// The only way to mint an `ErrorGuaranteed` outside `glyim-diag` is
    /// [`DiagSink::emit`]. This private constructor exists only for
    /// `emit` to call; keeping it `fn`-private (rather than `pub(crate)`)
    /// means even sibling modules in `glyim-diag` cannot forge a token.
    fn new() -> Self {
        Self(())
    }
}

/// M3.3(a) — emit a diagnostic into a `&mut Vec<GlyimDiagnostic>` and
/// mint an [`ErrorGuaranteed`] if it was an error (plan §6 M3.3 / §5.2
/// CT-5).
///
/// The type checker and HIR lowerer carry their diagnostic accumulator
/// as a `&mut Vec<GlyimDiagnostic>` (the `FnCtxt::diagnostics` and
/// `lower_*::diags` parameters), not a full [`DiagSink`]: the sink's
/// error-limit accounting lives at the *pipeline* level (one sink per
/// compilation, after all phases have run), while phase code simply
/// appends. To give those call sites the same type-level proof that an
/// error was reported — without forcing them to hold a `DiagSink` —
/// this helper centralizes the "push and mint" pair in `glyim-diag`,
/// where the [`ErrorGuaranteed`] constructor stays private.
///
/// Returns `Some(ErrorGuaranteed)` when `diag.is_error()`, `None`
/// otherwise (warnings/notes/helps). Call sites that propagate the
/// "an error was emitted" fact downstream take the `Option` and store
/// it (e.g. in a `Ty::Error(ErrorGuaranteed)` slot) or coerce to
/// `Result<_, ErrorGuaranteed>` with `.ok_or_else(|| token.unwrap())`.
/// Call sites that emit-and-continue call this and let the token drop
/// — the diagnostic is already in the Vec for the pipeline to render.
pub fn emit_diag(
    diagnostics: &mut Vec<GlyimDiagnostic>,
    diag: GlyimDiagnostic,
) -> Option<ErrorGuaranteed> {
    let guaranteed = if diag.is_error() {
        Some(ErrorGuaranteed::new())
    } else {
        None
    };
    diagnostics.push(diag);
    guaranteed
}

/// Record an *error-severity* diagnostic and mint its token — the
/// infallible face for call sites whose diagnostic severity is known at
/// the source (`GlyimDiagnostic::type_error` and friends).
///
/// [`emit_diag`] encodes "severity unknown at the call site" as
/// `Option`; this face exists because the CT-2 (M3.4) emit-and-carry
/// migration produced two dozen `emit_diag(..).expect(..)` call sites
/// whose `None` arm is unreachable by construction — each one a compiler
/// panic on its own invariant, exactly the class CT-8 (M3.5) ratchets to
/// zero. Here the token is minted **after** the diagnostic is recorded,
/// so "a token exists ⇒ a diagnostic was recorded" stays airtight; the
/// stronger "a token exists ⇒ the diagnostic was error-severity" is
/// pinned by the `debug_assert` at this one audited face (release builds
/// trust the call-site contract, test builds catch misuse).
pub fn emit_error_diag(
    diagnostics: &mut Vec<GlyimDiagnostic>,
    diag: GlyimDiagnostic,
) -> ErrorGuaranteed {
    debug_assert!(
        diag.is_error(),
        "emit_error_diag requires an error-severity diagnostic; use emit_diag"
    );
    let guaranteed = ErrorGuaranteed::new();
    diagnostics.push(diag);
    guaranteed
}

/// `DiagSink`.
pub struct DiagSink {
    diagnostics: Vec<GlyimDiagnostic>,
    error_count: usize,
    suppressed_count: usize,
    error_limit: usize,
    on_emit: Option<EmitCallback>,
}

impl DiagSink {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            error_count: 0,
            suppressed_count: 0,
            error_limit: std::env::var("GLYIM_ERR_LIMIT")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(50),
            // No default `on_emit`: diagnostics are *returned* to the caller
            // (via `into_diagnostics`), and the caller renders them. The
            // previous default logged every diagnostic through `tracing` at
            // `WARN`/`INFO`, so a compile printed each warning twice — once as
            // a `tracing` line and once (if it survived to the CLI) as a real
            // diagnostic — and printed diagnostics for *intermediate* phases
            // that the caller might legitimately suppress. Callers that want
            // live emission can install one via `with_on_emit`.
            on_emit: None,
        }
    }

    /// `with_error_limit`.
    #[must_use]
    pub fn with_error_limit(limit: usize) -> Self {
        Self {
            error_limit: limit,
            ..Self::new()
        }
    }

    /// `with_on_emit`.
    #[must_use]
    pub fn with_on_emit(on_emit: Option<EmitCallback>) -> Self {
        Self {
            on_emit,
            ..Self::new()
        }
    }

    /// M3.3(b) test seam: construct a sink pre-loaded with a diagnostic
    /// batch *without* running each through `emit`'s error-limit accounting.
    /// The ordering/dedup contract in [`DiagSink::into_diagnostics`] is a
    /// pure function of the batch, so the tests build the batch directly
    /// and assert the sort. Production code always goes through `emit`
    /// (which mints [`ErrorGuaranteed`] tokens and respects the limit);
    /// this constructor is `pub` so the test module in `src/tests/` can
    /// reach it, but it carries no contract beyond "the sink now holds
    /// these diagnostics".
    #[must_use]
    pub fn from_vec(diagnostics: Vec<GlyimDiagnostic>) -> Self {
        let error_count = diagnostics.iter().filter(|d| d.is_error()).count();
        Self {
            diagnostics,
            error_count,
            suppressed_count: 0,
            error_limit: std::env::var("GLYIM_ERR_LIMIT")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(50)
                .max(error_count),
            on_emit: None,
        }
    }

    /// emit a diagnostic into the sink. When the diagnostic carries
    /// [`DiagSeverity::Error`] and is not suppressed by the error limit,
    /// this mints and returns an [`ErrorGuaranteed`] token — the proof
    /// that an error was reported. A caller that needs to flow the
    /// "an error has been emitted" fact into a downstream API (e.g.
    /// constructing a `Ty::Error(ErrorGuaranteed)` in `glyim-typeck`)
    /// takes the `Option<ErrorGuaranteed>` and propagates it.
    ///
    /// Returns `None` for warnings/notes/helps (not failure) and for
    /// errors suppressed past the limit (never reported to the user).
    ///
    /// `#[must_use]` so a call site that silently drops the token gets a
    /// clippy warning — the M3.3(a) contract is that the token's
    /// existence must be acknowledged, even if only to bind it to `_`.
    /// The previous `()` return let every caller silently forget an
    /// error was emitted; this turns that silence into a lint.
    #[must_use]
    pub fn emit(&mut self, diag: GlyimDiagnostic) -> Option<ErrorGuaranteed> {
        if diag.is_error() {
            if self.error_count >= self.error_limit {
                self.suppressed_count += 1;
                return None;
            }
            self.error_count += 1;
        }
        if let Some(cb) = &mut self.on_emit {
            cb(&diag);
        }
        let guaranteed = if diag.is_error() {
            Some(ErrorGuaranteed::new())
        } else {
            None
        };
        self.diagnostics.push(diag);
        guaranteed
    }

    /// `has_errors`.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.error_count > 0
    }
    /// diagnostics.
    #[must_use]
    pub fn diagnostics(&self) -> &[GlyimDiagnostic] {
        &self.diagnostics
    }

    /// `into_diagnostics`.
    #[must_use]
    pub fn into_diagnostics(mut self) -> Vec<GlyimDiagnostic> {
        if self.suppressed_count > 0 {
            self.diagnostics
                .push(GlyimDiagnostic::internal_error(format!(
                    "Too many errors emitted; stopping now. ({} errors suppressed)",
                    self.suppressed_count
                )));
        }
        // T150-PATCHED [DIAG-1] / M3.3(b): deduplicate and stabilize the
        // ordering of the diagnostic list. Without this, a diagnostic
        // emitted twice (e.g. once during expansion and once during
        // re-check, or the same error surfaced by two phases) is shown
        // to the user twice, and the phase order is nondeterministic.
        //
        // The M3.3 sort key is `(file, lo, hi, code.category, code.number,
        // message)`: `file` first so a multi-file batch groups each
        // file's diagnostics together (the previous `(lo, code, message)`
        // key interleaved files by byte offset alone, which is
        // nondeterministic across phases), then `lo`, then `hi`, then
        // the code and message for a total order. Dedup uses the same
        // key so two diagnostics at the same `(file, lo, hi, code,
        // message)` collapse to one.
        self.diagnostics.sort_by(|a, b| {
            a.span
                .primary
                .file()
                .to_raw()
                .cmp(&b.span.primary.file().to_raw())
                .then_with(|| {
                    a.span
                        .primary
                        .lo()
                        .to_usize()
                        .cmp(&b.span.primary.lo().to_usize())
                })
                .then_with(|| {
                    a.span
                        .primary
                        .hi()
                        .to_usize()
                        .cmp(&b.span.primary.hi().to_usize())
                })
                .then_with(|| (a.code.category as u8).cmp(&(b.code.category as u8)))
                .then_with(|| a.code.number.cmp(&b.code.number))
                .then_with(|| a.message.cmp(&b.message))
        });
        self.diagnostics.dedup_by(|a, b| {
            a.span.primary.file() == b.span.primary.file()
                && a.span.primary.lo() == b.span.primary.lo()
                && a.span.primary.hi() == b.span.primary.hi()
                && a.code.category == b.code.category
                && a.code.number == b.code.number
                && a.message == b.message
        });
        self.diagnostics
    }
}

impl Default for DiagSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Extend<GlyimDiagnostic> for DiagSink {
    fn extend<T: IntoIterator<Item = GlyimDiagnostic>>(&mut self, iter: T) {
        // M3.3(a): each `emit` returns an `Option<ErrorGuaranteed>` token
        // that `extend` intentionally does not propagate (the trait's
        // signature is `fn extend(...)` returning `()`). Naming the
        // token `_guaranteed` documents the discard at the type level —
        // a reviewer reading this knows each pushed diagnostic's error
        // status was observed, not silently dropped.
        for d in iter {
            let _guaranteed = self.emit(d);
        }
    }
}

#[cfg(test)]
mod tests;
