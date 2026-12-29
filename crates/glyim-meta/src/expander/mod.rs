mod matcher;
mod substitution;
mod token_tree;

use crate::BuiltinMacro;
use glyim_core::interner::{Interner, Name};
use glyim_diag::GlyimDiagnostic;
use glyim_span::{
    ByteIdx, ExpnData, ExpnKind, FileId, HygieneCtx, Mark, Span, SyntaxContext, Transparency,
};
use glyim_syntax::{GlyimLang, GreenNode, SyntaxKind, SyntaxNode};
use glyim_vfs::Vfs;
use rowan::Language;
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use glyim_proc_macro::Registry;
use matcher::{MatchResult, Pattern, match_pattern};
use token_tree::{TokenTree, flatten_token_tree};

static RECURSION_LIMIT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// Total macro expansions allowed in one crate expansion. The recursion-depth
/// limit alone bounds *height*, not *breadth*: a macro that expands to two
/// copies of itself (`dup!() => {...} dup!() dup!()`) grows exponentially and
/// would exhaust memory long before depth 128. This budget bounds the total
/// work (the fuzz/DoS guard).
const MAX_MACRO_EXPANSIONS: usize = 100_000;

/// Largest file an `include!`/`include_str!`/`include_bytes!` may pull into a
/// compilation (64 MiB). Applies to the target file size before reading.
const MAX_INCLUDE_BYTES: u64 = 64 * 1024 * 1024;

/// Set the recursion limit for macro expansion.
/// Get the current recursion limit, or the default 128.
fn get_recursion_limit() -> u32 {
    *RECURSION_LIMIT.get().unwrap_or(&128)
}

#[derive(Clone, Debug)]
pub(crate) struct MacroArm {
    pattern: Pattern,
    expansion: Vec<TokenTree>,
}

#[derive(Clone, Debug)]
pub(crate) struct MacroDef {
    pub(crate) name: Name,
    arms: Vec<MacroArm>,
}

pub(crate) fn expand_crate(
    root: &SyntaxNode,
    interner: &mut Interner,
    hygiene: &mut HygieneCtx,
    registered: &[crate::MacroDef],
    current_file: FileId,
    vfs: Option<&Vfs>,
    proc_registry: Option<&Registry>,
) -> (GreenNode, Vec<GlyimDiagnostic>) {
    let mut expander =
        ExpanderImpl::new(hygiene, interner.clone(), current_file, vfs, proc_registry);
    // Register builtins from the public API
    for def in registered {
        if let crate::MacroKind::Builtin { handler, .. } = &def.kind {
            expander.registered_builtins.insert(def.name, *handler);
        }
    }
    expander.collect_macros(root, interner);
    let (green, diags) = expander.expand_node(root, 0);
    (green, diags)
}

pub(crate) fn expand_macro_invocation(
    name: Name,
    args: &SyntaxNode,
    call_site: Span,
    hygiene: &mut HygieneCtx,
    registered: &[crate::MacroDef],
    interner: &Interner,
    current_file: FileId,
    vfs: Option<&Vfs>,
    depth: u32,
    proc_registry: Option<&Registry>,
) -> (Option<GreenNode>, Vec<GlyimDiagnostic>) {
    let mut registered_builtins: FxHashMap<Name, BuiltinMacro> = FxHashMap::default();
    for def in registered {
        if let crate::MacroKind::Builtin { handler, .. } = &def.kind {
            registered_builtins.insert(def.name, *handler);
        }
    }

    // Check registered builtins first
    if let Some(handler) = registered_builtins.get(&name).copied() {
        let mut expander = ExpanderImpl {
            hygiene,
            macros: FxHashMap::default(),
            registered_builtins,
            diagnostics: Vec::new(),
            interner: interner.clone(),
            current_file,
            vfs,
            proc_registry,
            macro_expansions: 0,
        };
        return expander.expand_builtin(handler, name, args, call_site, depth);
    }

    let mut expander = ExpanderImpl {
        hygiene,
        macros: FxHashMap::default(),
        registered_builtins,
        diagnostics: Vec::new(),
        interner: interner.clone(),
        current_file,
        vfs,
        proc_registry,
        macro_expansions: 0,
    };
    let (green, diags) = expander.expand_macro_call(name, args, call_site, depth);
    expander.diagnostics.extend(diags);
    (green, expander.diagnostics)
}

pub(crate) struct ExpanderImpl<'a> {
    hygiene: &'a mut HygieneCtx,
    macros: FxHashMap<Name, MacroDef>,
    registered_builtins: FxHashMap<Name, BuiltinMacro>,
    diagnostics: Vec<GlyimDiagnostic>,
    interner: Interner,
    /// File id of the source currently being expanded (anchors line!/column!/
    /// file!/include! to the real source; defaults to `FileId::BOGUS`).
    current_file: FileId,
    /// Optional VFS for resolving include! paths and computing real line/col.
    vfs: Option<&'a Vfs>,
    /// Optional registry of procedural macros (loaded via `glyim-proc-macro`'s
    /// two-stage compile, or registered in-process for tests). When a
    /// `MacroKind::Proc` invocation is found and the registry contains its
    /// name, the expansion is delegated to the registered function (Phase 9.2).
    proc_registry: Option<&'a Registry>,
    /// Number of macro expansions performed so far (bounded by
    /// `MAX_MACRO_EXPANSIONS`).
    macro_expansions: usize,
}

impl<'a> ExpanderImpl<'a> {
    pub(crate) fn new(
        hygiene: &'a mut HygieneCtx,
        interner: Interner,
        current_file: FileId,
        vfs: Option<&'a Vfs>,
        proc_registry: Option<&'a Registry>,
    ) -> Self {
        let mut registered_builtins: FxHashMap<Name, BuiltinMacro> = FxHashMap::default();
        // Default builtin macro set. Only macros the stdlib does not itself
        // define are registered here — the stdlib defines its own
        // `println!`/`print!`/`eprintln!`/`eprint!`/`panic!` as declarative
        // macros (in `io.g` / `panic.g`), and those must resolve through the
        // user-macro path, not be shadowed by builtins.
        for (name, handler) in [
            ("format", BuiltinMacro::Format),
            ("vec", BuiltinMacro::Vec),
            ("matches", BuiltinMacro::Matches),
            ("concat", BuiltinMacro::Concat),
            ("concat_idents", BuiltinMacro::ConcatIdents),
            ("stringify", BuiltinMacro::Stringify),
            ("file", BuiltinMacro::File),
            ("line", BuiltinMacro::Line),
            ("column", BuiltinMacro::Column),
            ("env", BuiltinMacro::Env),
            ("option_env", BuiltinMacro::OptionEnv),
            ("include_str", BuiltinMacro::IncludeStr),
            ("include_bytes", BuiltinMacro::IncludeBytes),
            ("include", BuiltinMacro::Include),
            ("assert", BuiltinMacro::Assert),
            ("assert_eq", BuiltinMacro::Assert),
            ("assert_ne", BuiltinMacro::Assert),
            ("debug_assert", BuiltinMacro::Assert),
            ("debug_assert_eq", BuiltinMacro::Assert),
            ("debug_assert_ne", BuiltinMacro::Assert),
            ("write", BuiltinMacro::Write),
            ("writeln", BuiltinMacro::Write),
        ] {
            registered_builtins.insert(interner.intern(name), handler);
        }
        Self {
            hygiene,
            macros: FxHashMap::default(),
            registered_builtins,
            diagnostics: Vec::new(),
            interner,
            current_file,
            vfs,
            proc_registry,
            macro_expansions: 0,
        }
    }

    pub(crate) fn collect_macros(&mut self, node: &SyntaxNode, _interner: &mut Interner) {
        for child in node.children() {
            if child.kind() == SyntaxKind::MacroDef {
                if let Some(def) = self.parse_macro_def(&child) {
                    self.macros.insert(def.name, def);
                }
            } else {
                self.collect_macros(&child, _interner);
            }
        }
    }

    fn parse_macro_def(&mut self, node: &SyntaxNode) -> Option<MacroDef> {
        let mut ident_text = None;
        for child in node.children_with_tokens() {
            if child.kind() == SyntaxKind::Ident {
                ident_text = child.into_token().map(|t| t.text().to_string());
                break;
            }
        }
        let name_str = ident_text?;
        let name = self.interner.intern(&name_str);
        let mut arms = Vec::new();
        for arm_node in node.children().filter(|n| n.kind() == SyntaxKind::MacroArm) {
            if let Some(arm) = self.parse_macro_arm(&arm_node) {
                arms.push(arm);
            }
        }
        Some(MacroDef { name, arms })
    }

    fn parse_macro_arm(&self, node: &SyntaxNode) -> Option<MacroArm> {
        let mut children = node.children();
        let pattern_node = children.find(|c| c.kind() == SyntaxKind::TokenTree)?;
        let pattern = self.parse_pattern(&pattern_node)?;
        let expansion_node = children.find(|c| c.kind() == SyntaxKind::TokenTree)?;
        let expansion = self.parse_expansion(&expansion_node);
        Some(MacroArm { pattern, expansion })
    }

    fn parse_pattern(&self, node: &SyntaxNode) -> Option<Pattern> {
        matcher::parse_pattern_from_node(node)
    }

    fn parse_expansion(&self, node: &SyntaxNode) -> Vec<TokenTree> {
        token_tree::collect_token_trees(node)
    }

    pub(crate) fn expand_node(
        &mut self,
        node: &SyntaxNode,
        depth: u32,
    ) -> (GreenNode, Vec<GlyimDiagnostic>) {
        use rowan::GreenNodeBuilder;
        let mut builder = GreenNodeBuilder::new();
        let mut diagnostics = Vec::new();

        self.expand_node_recursive(node, depth, &mut builder, &mut diagnostics);

        let green = builder.finish();
        (green, diagnostics)
    }

    fn expand_node_recursive(
        &mut self,
        node: &SyntaxNode,
        depth: u32,
        builder: &mut rowan::GreenNodeBuilder,
        diagnostics: &mut Vec<GlyimDiagnostic>,
    ) {
        if node.kind() == SyntaxKind::MacroCall {
            let (expanded_green, mut diags) = self.try_expand_macro_call(node, depth);
            diagnostics.append(&mut diags);
            if let Some(green) = expanded_green {
                // Re-parse the expanded token stream in a function body context
                // so that expression/statement tokens are correctly parsed as MacroCalls.
                let temp_root = SyntaxNode::new_root(green.clone());
                let token_text = temp_root.text().to_string();
                // The reparse context must match the position the expansion
                // lands in. Expression/statement-position macros (the vast
                // majority) are reparsed inside a function body; an
                // *item*-position macro (`include!("items.g");` at the top
                // level) must be reparsed as items, or the wrapper's `fn`
                // scaffolding swallows the result and the spliced items
                // never appear.
                let in_item_position = node.parent().is_some_and(|p| {
                    matches!(p.kind(), SyntaxKind::SourceFile | SyntaxKind::Module)
                });
                let wrapped = if in_item_position {
                    token_text
                } else {
                    format!("fn __glyim_expanded() {{ {token_text} }}")
                };
                let parse_result = glyim_frontend::parse_to_syntax(&wrapped, FileId::BOGUS);
                let reparsed_root = parse_result.root;
                if in_item_position {
                    // Item-position expansion: the reparse produced items at
                    // the top level, so emit every child verbatim (recursing
                    // for nested macro calls). The function-body logic below
                    // looks for a `FnDef` and would find none here, silently
                    // dropping the included items.
                    for child in reparsed_root.children_with_tokens() {
                        match child {
                            rowan::NodeOrToken::Node(n) => {
                                self.expand_node_recursive(&n, depth + 1, builder, diagnostics);
                            }
                            rowan::NodeOrToken::Token(t) => {
                                let kind = GlyimLang::kind_to_raw(t.kind());
                                builder.token(kind, t.text());
                            }
                        }
                    }
                    return;
                }
                // Find the function body block and expand its statements
                for child in reparsed_root.children_with_tokens() {
                    match child {
                        rowan::NodeOrToken::Node(n) => {
                            if n.kind() == SyntaxKind::FnDef
                                && let Some(block) =
                                    n.children().find(|c| c.kind() == SyntaxKind::Block)
                            {
                                // Skip the Block's own `{`/`}` delimiter tokens.
                                // `children_with_tokens()` yields them, but they
                                // are NOT part of the expanded expression — the
                                // wrapper `fn __glyim_expanded() { ... }` is
                                // scaffolding we added for the reparse. Emitting
                                // them wraps the expansion in a spurious block:
                                // `format!(..)` in struct-field position became
                                // `Foo { f: { "" } }`, which the field-collector
                                // cannot lower (no expr node inside the field),
                                // silently dropping the field and producing
                                // "missing field" diagnostics. The same leak also
                                // produced stray `{`/`}` in any expansion
                                // returned from a non-statement position.
                                for stmt in block.children_with_tokens().filter(|el| {
                                    !matches!(el.kind(), SyntaxKind::LBrace | SyntaxKind::RBrace)
                                }) {
                                    match stmt {
                                        // Unwrap a single-expression `ExprStmt`
                                        // (no trailing semicolon) into its inner
                                        // expression. The wrapper function
                                        // forced statement context on the
                                        // reparse, so `format!(..)` inside
                                        // `fn __glyim_expanded() {{ .. }}` becomes
                                        // `ExprStmt { <expr> }`. Emitting that
                                        // `ExprStmt` node leaks statement
                                        // structure into expression positions:
                                        // a struct field becomes
                                        // `Field {{ name: ExprStmt { expr } }}`,
                                        // which the field-collector can't
                                        // recognize (no direct expr-node child),
                                        // silently dropping the field. The
                                        // expansion was an expression to begin
                                        // with, so strip the statement wrapper.
                                        rowan::NodeOrToken::Node(s)
                                            if s.kind() == SyntaxKind::ExprStmt =>
                                        {
                                            for inner in s.children_with_tokens() {
                                                match inner {
                                                    rowan::NodeOrToken::Node(m) => {
                                                        self.expand_node_recursive(
                                                            &m,
                                                            depth + 1,
                                                            builder,
                                                            diagnostics,
                                                        );
                                                    }
                                                    rowan::NodeOrToken::Token(t) => {
                                                        let kind = GlyimLang::kind_to_raw(t.kind());
                                                        builder.token(kind, t.text());
                                                    }
                                                }
                                            }
                                        }
                                        rowan::NodeOrToken::Node(s) => {
                                            self.expand_node_recursive(
                                                &s,
                                                depth + 1,
                                                builder,
                                                diagnostics,
                                            );
                                        }
                                        rowan::NodeOrToken::Token(t) => {
                                            let kind = GlyimLang::kind_to_raw(t.kind());
                                            builder.token(kind, t.text());
                                        }
                                    }
                                }
                            }
                        }
                        rowan::NodeOrToken::Token(t) => {
                            let kind = GlyimLang::kind_to_raw(t.kind());
                            builder.token(kind, t.text());
                        }
                    }
                }
                return;
            }
        }

        if node.kind() == SyntaxKind::MacroDef {
            return;
        }

        // Copy other nodes recursively
        builder.start_node(GlyimLang::kind_to_raw(node.kind()));
        for child in node.children_with_tokens() {
            match child {
                rowan::NodeOrToken::Node(n) => {
                    self.expand_node_recursive(&n, depth, builder, diagnostics);
                }
                rowan::NodeOrToken::Token(t) => {
                    let kind = GlyimLang::kind_to_raw(t.kind());
                    builder.token(kind, t.text());
                }
            }
        }
        builder.finish_node();
    }

    /// Find the macro name in a `MacroCall` node.
    /// The macro name is the Ident token immediately before the `!` token.
    fn find_macro_name(node: &SyntaxNode) -> Option<String> {
        let mut last_ident: Option<String> = None;
        for child in node.children_with_tokens() {
            match &child {
                rowan::NodeOrToken::Token(t) => {
                    if t.kind() == SyntaxKind::Bang {
                        // Found `!` — return the ident we saw just before it
                        return last_ident;
                    }
                    if t.kind() == SyntaxKind::Ident {
                        last_ident = Some(t.text().to_string());
                    } else {
                        last_ident = None;
                    }
                }
                rowan::NodeOrToken::Node(n) => {
                    // Recurse into child nodes, but only use result if we
                    // haven't seen a `!` at this level
                    if let Some(ident) = Self::find_macro_name(n) {
                        return Some(ident);
                    }
                    last_ident = None;
                }
            }
        }
        // If no `!` found, fall back to the first ident we saw
        last_ident
    }

    fn try_expand_macro_call(
        &mut self,
        node: &SyntaxNode,
        depth: u32,
    ) -> (Option<GreenNode>, Vec<GlyimDiagnostic>) {
        if depth > get_recursion_limit() {
            // `node` is the macro-call syntax node; use its byte range so the
            // diagnostic points at the offending expansion instead of
            // `Span::DUMMY`.
            let range = node.text_range();
            let span = glyim_span::Span::range(
                glyim_span::FileId::from_usize(u32::MAX as usize),
                glyim_span::ByteIdx::from_usize(u32::from(range.start()) as usize),
                glyim_span::ByteIdx::from_usize(u32::from(range.end()) as usize),
                glyim_span::SyntaxContext::ROOT,
            );
            return (
                None,
                vec![GlyimDiagnostic::type_error(
                    span,
                    "macro recursion limit exceeded",
                )],
            );
        }
        if self.macro_expansions >= MAX_MACRO_EXPANSIONS {
            let range = node.text_range();
            let span = glyim_span::Span::range(
                glyim_span::FileId::from_usize(u32::MAX as usize),
                glyim_span::ByteIdx::from_usize(u32::from(range.start()) as usize),
                glyim_span::ByteIdx::from_usize(u32::from(range.end()) as usize),
                glyim_span::SyntaxContext::ROOT,
            );
            return (
                None,
                vec![GlyimDiagnostic::type_error(
                    span,
                    "macro expansion budget exceeded",
                )],
            );
        }
        self.macro_expansions += 1;

        // Find the macro name (the ident before the ! token)
        let ident_text = Self::find_macro_name(node);
        let name_token_text = match ident_text {
            Some(t) => t,
            None => return (None, Vec::new()),
        };

        let name = self.interner.intern(&name_token_text);
        let args_node = match node.children().find(|c| c.kind() == SyntaxKind::TokenTree) {
            Some(n) => n,
            None => return (None, Vec::new()),
        };

        let call_site = self.span_from_node(node);

        // §3.5.29 fix: user macros take precedence over builtins. The
        // stdlib defines assert!/assert_eq!/assert_ne!/debug_assert!/
        // panic!/unreachable!/unimplemented! in panic.g; those must
        // resolve through the user-macro path (see the header comment at
        // line 140-144: "must resolve through the user-macro path, not be
        // shadowed by builtins"). Only when no user-macro def exists do
        // we fall back to the builtin — which is still useful for
        // fixtures that don't load the stdlib (`assert_false.g` etc.).
        if !self.macros.contains_key(&name)
            && let Some(handler) = self.registered_builtins.get(&name).copied()
        {
            return self.expand_builtin(handler, name, &args_node, call_site, depth);
        }

        self.expand_macro_call(name, &args_node, call_site, depth)
    }

    fn expand_macro_call(
        &mut self,
        name: Name,
        args_node: &SyntaxNode,
        call_site: Span,
        depth: u32,
    ) -> (Option<GreenNode>, Vec<GlyimDiagnostic>) {
        // Phase 9.2: procedural macro dispatch. Proc macros are dispatched via
        // the registry and are NOT present in `self.macros` (which only holds
        // declarative macro arms), so this check runs before the declarative
        // lookup. The registry is populated by the two-stage proc-macro build
        // (`glyim_proc_macro::load_cdylib`) or registered in-process for tests.
        if let Some(reg) = self.proc_registry {
            let name_str = self.interner.resolve(name);
            if reg.contains(name_str) {
                let input: Vec<(SyntaxKind, String)> = flatten_token_tree(args_node)
                    .iter()
                    .map(|t| (t.kind().unwrap_or(SyntaxKind::Error), t.text().to_string()))
                    .collect();
                if let Some(output) = reg.expand(name_str, &input) {
                    // The dylib's token stream is untrusted input: the ABI
                    // decoder maps a kind outside the compiler's kind space
                    // to `SyntaxKind::Error`. A macro has no lexer, so an
                    // `Error` token in its output can only be that fallback
                    // (or a deliberately corrupt stream) - reject it with a
                    // diagnostic here. Letting it through would hand the
                    // parser a token nobody reported on, and the parser's
                    // recovery silently accepts `Error` tokens on the
                    // assumption that the lexer already diagnosed them.
                    if let Some(pos) = output.iter().position(|(k, _)| *k == SyntaxKind::Error) {
                        return (
                            None,
                            vec![GlyimDiagnostic::macro_error(
                                call_site,
                                format!(
                                    "proc macro '{name_str}' returned an invalid token at index {pos}: \
                                     its kind is outside the compiler's token-kind space"
                                ),
                            )],
                        );
                    }
                    let trees: Vec<TokenTree> = output
                        .into_iter()
                        .map(|(k, txt)| TokenTree::Token(k, SmolStr::from(txt)))
                        .collect();
                    let green = self.build_expansion_green(&trees, call_site, depth, name, true);
                    return (Some(green), Vec::new());
                }
            }
        }

        let def = match self.macros.get(&name) {
            Some(d) => d.clone(),
            None => return (None, Vec::new()),
        };

        let args = flatten_token_tree(args_node);
        let name_str = self.interner.resolve(name);

        for arm in &def.arms {
            let result = match_pattern(&arm.pattern, &args);
            match result {
                MatchResult::FullMatch(bindings) => {
                    match substitution::substitute(&arm.expansion, &bindings) {
                        Ok(expanded) => {
                            let expanded_green = self
                                .build_expansion_green(&expanded, call_site, depth, name, false);
                            return (Some(expanded_green), Vec::new());
                        }
                        Err(unbound) => {
                            return (
                                None,
                                vec![GlyimDiagnostic::macro_error(
                                    call_site,
                                    format!(
                                        "unbound metavariable `${unbound}` in macro '{name_str}' expansion; \
                                         it is not captured by any matcher fragment"
                                    ),
                                )],
                            );
                        }
                    }
                }
                MatchResult::PartialMatch => continue,
                MatchResult::NoMatch => continue,
            }
        }

        (
            None,
            vec![GlyimDiagnostic::type_error(
                call_site,
                format!("no matching macro arm for macro '{name_str}'"),
            )],
        )
    }

    /// T084-PATCHED [MAC-6]: strip the outer parentheses from a macro's
    /// argument token stream. Supports both shapes the expander produces:
    ///   1. `args_tt == [Group(LParen, inner, RParen)]`
    ///   2. `args_tt == [Token(LParen), ..., Token(RParen)]`
    fn extract_paren_args(args_tt: &[TokenTree]) -> Vec<TokenTree> {
        if args_tt.len() == 1 {
            if let TokenTree::Group(SyntaxKind::LParen, inner, SyntaxKind::RParen) = &args_tt[0] {
                return inner.clone();
            }
        }
        let first_is_lparen = matches!(
            args_tt.first(),
            Some(TokenTree::Token(SyntaxKind::LParen, _))
        );
        let last_is_rparen = matches!(
            args_tt.last(),
            Some(TokenTree::Token(SyntaxKind::RParen, _))
        );
        if first_is_lparen && last_is_rparen && args_tt.len() >= 2 {
            return args_tt[1..args_tt.len() - 1].to_vec();
        }
        args_tt.to_vec()
    }

    /// T084-PATCHED [MAC-6]: split the argument list on the first top-level
    /// comma. Returns `(first, rest)` where `rest` may be empty. Only
    /// top-level commas count -- commas inside a nested group are preserved.
    fn split_top_level_comma(args: &[TokenTree]) -> (Vec<TokenTree>, Vec<TokenTree>) {
        let mut depth: i32 = 0;
        for (i, tt) in args.iter().enumerate() {
            if let TokenTree::Token(kind, _) = tt {
                match kind {
                    SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => depth += 1,
                    SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => depth -= 1,
                    SyntaxKind::Comma if depth == 0 => {
                        return (args[..i].to_vec(), args[i + 1..].to_vec());
                    }
                    _ => {}
                }
            }
        }
        (args.to_vec(), Vec::new())
    }

    /// T084-PATCHED [MAC-6]: emit `{ if !(<cond>) { loop {} } }`.
    fn build_assert_fail_guard(cond: Vec<TokenTree>) -> Vec<TokenTree> {
        let negated = vec![
            TokenTree::Token(SyntaxKind::Bang, SmolStr::from("!")),
            TokenTree::Group(SyntaxKind::LParen, cond, SyntaxKind::RParen),
        ];
        let loop_body = vec![
            TokenTree::Token(SyntaxKind::KwLoop, SmolStr::from("loop")),
            TokenTree::Group(SyntaxKind::LBrace, Vec::new(), SyntaxKind::RBrace),
        ];
        let if_body = vec![
            TokenTree::Token(SyntaxKind::KwIf, SmolStr::from("if")),
            TokenTree::Group(SyntaxKind::LParen, negated, SyntaxKind::RParen),
            TokenTree::Group(SyntaxKind::LBrace, loop_body, SyntaxKind::RBrace),
        ];
        vec![TokenTree::Group(
            SyntaxKind::LBrace,
            if_body,
            SyntaxKind::RBrace,
        )]
    }

    /// T084-PATCHED [MAC-6]: build `(<a>) <op> (<b>)`.
    fn build_binop_expr(
        a: Vec<TokenTree>,
        op: SyntaxKind,
        op_text: &str,
        b: Vec<TokenTree>,
    ) -> Vec<TokenTree> {
        vec![
            TokenTree::Group(SyntaxKind::LParen, a, SyntaxKind::RParen),
            TokenTree::Token(op, SmolStr::from(op_text)),
            TokenTree::Group(SyntaxKind::LParen, b, SyntaxKind::RParen),
        ]
    }

    /// Expand a builtin macro.
    /// Resolve an `include!` family path under the include path policy.
    ///
    /// When the caller's source path is known (the compiler pipeline always
    /// sets the VFS), a relative path is resolved against the including file's
    /// directory and the canonical target must stay inside that directory;
    /// absolute paths and `..` escapes are refused. The policy also caps the
    /// target file size at `MAX_INCLUDE_BYTES` so a hostile include cannot
    /// exhaust memory. Without a known caller path (library callers /
    /// `FileId::BOGUS` fixtures) the requested path is returned as-is.
    fn resolve_include_path(
        &self,
        requested: &str,
        call_site: Span,
        macro_name: &str,
    ) -> Result<std::path::PathBuf, String> {
        use std::path::Path;
        let path = Path::new(requested);
        let caller_dir = self
            .vfs
            .and_then(|vfs| vfs.file_path(call_site.file()))
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let Some(dir) = caller_dir else {
            return Ok(path.to_path_buf());
        };
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            dir.join(path)
        };
        let Ok(canon_dir) = std::fs::canonicalize(&dir) else {
            return Ok(resolved);
        };
        // A missing target is left to the caller's read, which produces the
        // historical read-error diagnostic; policy applies to existing targets.
        if let Ok(canon_target) = std::fs::canonicalize(&resolved) {
            if !canon_target.starts_with(&canon_dir) {
                return Err(format!(
                    "{macro_name}! path '{requested}' escapes the including file's directory; includes are confined to the source directory"
                ));
            }
            if let Ok(meta) = std::fs::metadata(&canon_target)
                && meta.len() > MAX_INCLUDE_BYTES
            {
                return Err(format!(
                    "{macro_name}! target '{}' is {} bytes; the include size limit is {MAX_INCLUDE_BYTES} bytes",
                    canon_target.display(),
                    meta.len()
                ));
            }
            return Ok(canon_target);
        }
        Ok(resolved)
    }

    fn expand_builtin(
        &mut self,
        handler: BuiltinMacro,
        name: Name,
        args_node: &SyntaxNode,
        call_site: Span,
        _depth: u32,
    ) -> (Option<GreenNode>, Vec<GlyimDiagnostic>) {
        use std::fs;
        let expanded_trees = match handler {
            BuiltinMacro::File => {
                // file!() expands to the path of the source file (relative to
                // the VFS path when available, else the file id).
                let name = if let Some(vfs) = self.vfs {
                    vfs.file_path(call_site.file()).map_or_else(
                        || format!("file_{}", call_site.file().to_raw()),
                        |p| p.to_string_lossy().into_owned(),
                    )
                } else if call_site.file().to_raw() == u32::MAX {
                    String::from("<bogus>")
                } else {
                    format!("file_{}", call_site.file().to_raw())
                };
                // T170-PATCHED [MAC-7]: escape both backslash and double
                // quote. The previous `name.replace('\\', "\\\\")` only
                // handled backslashes, so a filename containing `"` would
                // break the produced string literal (`"a"b"` → reparse
                // garbage).
                let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
                let text = SmolStr::from(format!("\"{escaped}\""));
                vec![TokenTree::Token(SyntaxKind::StringLit, text)]
            }
            BuiltinMacro::Line => {
                // line!() expands to the 1-based line number of the call site.
                let line_num = self.line_col_of(call_site).0;
                vec![TokenTree::Token(
                    SyntaxKind::IntLit,
                    SmolStr::from(line_num.to_string()),
                )]
            }
            BuiltinMacro::Column => {
                // column!() expands to the 1-based column number of the call site.
                let col_num = self.line_col_of(call_site).1;
                vec![TokenTree::Token(
                    SyntaxKind::IntLit,
                    SmolStr::from(col_num.to_string()),
                )]
            }
            BuiltinMacro::Env => {
                // env!("VAR") reads an environment variable at compile time and
                // errors if it is not set.
                let args_tt = flatten_token_tree(args_node);
                match first_string_lit(&args_tt) {
                    Some(var_name) => match std::env::var(var_name) {
                        Ok(val) => {
                            // T170-PATCHED [MAC-7]: escape quotes and
                            // backslashes so an env value like `a"b` or
                            // `a\\b` doesn't corrupt the produced literal.
                            let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
                            let lit = SmolStr::from(format!("\"{escaped}\""));
                            vec![TokenTree::Token(SyntaxKind::StringLit, lit)]
                        }
                        Err(_) => {
                            return (
                                None,
                                vec![GlyimDiagnostic::type_error(
                                    call_site,
                                    format!("environment variable '{var_name}' not found"),
                                )],
                            );
                        }
                    },
                    None => {
                        return (
                            None,
                            vec![GlyimDiagnostic::type_error(
                                call_site,
                                "env! expects one string literal argument".to_string(),
                            )],
                        );
                    }
                }
            }
            BuiltinMacro::OptionEnv => {
                // option_env!("VAR") reads an environment variable at compile
                // time, expanding to `None` if absent and `Some("value")` if set
                // (sibling of `env!`, plan §21.1).
                let args_tt = flatten_token_tree(args_node);
                match first_string_lit(&args_tt) {
                    Some(var_name) => {
                        let token = match std::env::var(var_name) {
                            Ok(val) => {
                                // T170-PATCHED [MAC-7]: same escaping as env!.
                                let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
                                SmolStr::from(format!("Some(\"{escaped}\")"))
                            }
                            Err(_) => SmolStr::from("None"),
                        };
                        vec![TokenTree::Token(SyntaxKind::Ident, token)]
                    }
                    None => {
                        return (
                            None,
                            vec![GlyimDiagnostic::type_error(
                                call_site,
                                "option_env! expects one string literal argument".to_string(),
                            )],
                        );
                    }
                }
            }
            BuiltinMacro::IncludeStr => {
                // include_str!("path") reads the file as UTF-8 and expands to a
                // string literal. Invalid UTF-8 is a hard error (no lossy
                // conversion), per plan §21.2.
                let args_tt = flatten_token_tree(args_node);
                match first_string_lit(&args_tt) {
                    Some(path_str) => {
                        let resolved =
                            match self.resolve_include_path(path_str, call_site, "include_str") {
                                Ok(path) => path,
                                Err(message) => {
                                    return (
                                        None,
                                        vec![GlyimDiagnostic::type_error(call_site, message)],
                                    );
                                }
                            };
                        match fs::read_to_string(&resolved) {
                            Ok(content) => {
                                let escaped = content.replace('\\', "\\\\").replace('"', "\\\"");
                                let lit = SmolStr::from(format!("\"{escaped}\""));
                                vec![TokenTree::Token(SyntaxKind::StringLit, lit)]
                            }
                            Err(e) => {
                                return (
                                    None,
                                    vec![GlyimDiagnostic::type_error(
                                        call_site,
                                        format!(
                                            "failed to read file '{}' as UTF-8: {}",
                                            resolved.display(),
                                            e
                                        ),
                                    )],
                                );
                            }
                        }
                    }
                    None => {
                        return (
                            None,
                            vec![GlyimDiagnostic::type_error(
                                call_site,
                                "include_str! expects one string literal argument".to_string(),
                            )],
                        );
                    }
                }
            }
            BuiltinMacro::IncludeBytes => {
                // include_bytes!("path") reads the file as raw bytes and expands
                // to a bracketed integer-array literal `[b0, b1, ...]` (parseable
                // as an array of `u8`), per plan §21.2.
                let args_tt = flatten_token_tree(args_node);
                match first_string_lit(&args_tt) {
                    Some(path_str) => {
                        let resolved =
                            match self.resolve_include_path(path_str, call_site, "include_bytes") {
                                Ok(path) => path,
                                Err(message) => {
                                    return (
                                        None,
                                        vec![GlyimDiagnostic::type_error(call_site, message)],
                                    );
                                }
                            };
                        match fs::read(&resolved) {
                            Ok(bytes) => {
                                let mut inner = Vec::with_capacity(bytes.len() * 2);
                                for (i, b) in bytes.iter().enumerate() {
                                    if i > 0 {
                                        inner.push(TokenTree::Token(
                                            SyntaxKind::Comma,
                                            SmolStr::from(","),
                                        ));
                                    }
                                    inner.push(TokenTree::Token(
                                        SyntaxKind::IntLit,
                                        SmolStr::from(b.to_string()),
                                    ));
                                }
                                vec![TokenTree::Group(
                                    SyntaxKind::LBracket,
                                    inner,
                                    SyntaxKind::RBracket,
                                )]
                            }
                            Err(e) => {
                                return (
                                    None,
                                    vec![GlyimDiagnostic::type_error(
                                        call_site,
                                        format!(
                                            "failed to read file '{}': {}",
                                            resolved.display(),
                                            e
                                        ),
                                    )],
                                );
                            }
                        }
                    }
                    None => {
                        return (
                            None,
                            vec![GlyimDiagnostic::type_error(
                                call_site,
                                "include_bytes! expects one string literal argument".to_string(),
                            )],
                        );
                    }
                }
            }
            BuiltinMacro::Include => {
                // `include!("path")` splices the file's *tokens* into the
                // program at the call site: `include!("items.g");` at item
                // position includes the items. Resolve the path exactly as
                // `include_str!` does (absolute wins, otherwise relative to
                // the calling file), read it, and lex it back into a token
                // tree — `build_expansion_green` then turns that into the
                // green node the driver splices in.
                let args_tt = flatten_token_tree(args_node);
                let Some(path_str) = first_string_lit(&args_tt) else {
                    return (
                        None,
                        vec![GlyimDiagnostic::type_error(
                            call_site,
                            "include! expects a string literal path".to_string(),
                        )],
                    );
                };
                let resolved = match self.resolve_include_path(path_str, call_site, "include") {
                    Ok(path) => path,
                    Err(message) => {
                        return (None, vec![GlyimDiagnostic::type_error(call_site, message)]);
                    }
                };
                let content = match fs::read_to_string(&resolved) {
                    Ok(s) => s,
                    Err(e) => {
                        return (
                            None,
                            vec![GlyimDiagnostic::type_error(
                                call_site,
                                format!(
                                    "failed to read included file '{}': {}",
                                    resolved.display(),
                                    e
                                ),
                            )],
                        );
                    }
                };
                // Lex with trivia so comments/whitespace round-trip, then
                // emit each token as a `TokenTree::Token`.
                let lexed = glyim_frontend::lex_with_trivia(&content, call_site.file());
                let trees: Vec<TokenTree> = lexed
                    .tokens
                    .iter()
                    .map(|t| TokenTree::Token(t.kind, t.text.clone()))
                    .collect();
                let green = self.build_expansion_green(&trees, call_site, _depth, name, false);
                return (Some(green), Vec::new());
            }
            BuiltinMacro::Concat => {
                // concat!(a, b, ...) concatenates string representations, skipping punctuation
                let args_tt = flatten_token_tree(args_node);
                let mut result = String::new();
                for tt in &args_tt {
                    match tt {
                        TokenTree::Token(kind, text) => {
                            // Skip tokens that are punctuation (commas, semicolons, colons, parentheses, braces, brackets)
                            let text_str = text.as_str();
                            if text_str == ","
                                || text_str == ";"
                                || text_str == ":"
                                || text_str == "("
                                || text_str == ")"
                                || text_str == "{"
                                || text_str == "}"
                                || text_str == "["
                                || text_str == "]"
                            {
                                continue;
                            }
                            // For string literals, strip quotes
                            if *kind == SyntaxKind::StringLit {
                                result.push_str(strip_string_quotes(text_str));
                            } else {
                                result.push_str(text_str);
                            }
                        }
                        TokenTree::Group(_open, inner, _close) => {
                            // Recursively flatten group content (ignore delimiters)
                            for inner_tt in inner {
                                if let TokenTree::Token(kind, text) = inner_tt {
                                    let text_str = text.as_str();
                                    if text_str == "," || text_str == ";" || text_str == ":" {
                                        continue;
                                    }
                                    if *kind == SyntaxKind::StringLit {
                                        result.push_str(strip_string_quotes(text_str));
                                    } else {
                                        result.push_str(text_str);
                                    }
                                } else if let TokenTree::Group(_, inner2, _) = inner_tt {
                                    // Flatten further groups (avoid recursion for simplicity - just skip)
                                    for inn in inner2 {
                                        if let TokenTree::Token(kind, text) = inn {
                                            let text_str = text.as_str();
                                            if text_str == "," || text_str == ";" || text_str == ":"
                                            {
                                                continue;
                                            }
                                            if *kind == SyntaxKind::StringLit {
                                                result.push_str(strip_string_quotes(text_str));
                                            } else {
                                                result.push_str(text_str);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        TokenTree::DollarCrate => {
                            result.push_str("$crate");
                        }
                    }
                }
                let lit = SmolStr::from(format!("\"{result}\""));
                vec![TokenTree::Token(SyntaxKind::StringLit, lit)]
            }
            BuiltinMacro::ConcatIdents => {
                // concat_idents!(a, b, ...) joins the textual content of each
                // identifier argument into a single new identifier token.
                // Per plan §21.3, the synthesized identifier does NOT inherit any
                // one argument's hygiene context; it is emitted with the root
                // syntax context so it resolves like a regular identifier.
                let args_tt = flatten_token_tree(args_node);
                let mut result = String::new();
                for tt in &args_tt {
                    match tt {
                        TokenTree::Token(kind, text) => {
                            let text_str = text.as_str();
                            // Skip punctuation separators (commas, etc.).
                            if text_str == ","
                                || text_str == ";"
                                || text_str == ":"
                                || text_str == "("
                                || text_str == ")"
                                || text_str == "{"
                                || text_str == "}"
                                || text_str == "["
                                || text_str == "]"
                            {
                                continue;
                            }
                            // For string literals, strip the surrounding quotes.
                            if *kind == SyntaxKind::StringLit {
                                result.push_str(strip_string_quotes(text_str));
                            } else {
                                result.push_str(text_str);
                            }
                        }
                        TokenTree::Group(_open, inner, _close) => {
                            for inner_tt in inner {
                                if let TokenTree::Token(_kind, text) = inner_tt {
                                    let text_str = text.as_str();
                                    if text_str == "," || text_str == ";" || text_str == ":" {
                                        continue;
                                    }
                                    result.push_str(text_str);
                                }
                            }
                        }
                        TokenTree::DollarCrate => {
                            result.push_str("$crate");
                        }
                    }
                }
                if result.is_empty() {
                    return (
                        None,
                        vec![GlyimDiagnostic::type_error(
                            call_site,
                            "concat_idents! requires at least one identifier argument".to_string(),
                        )],
                    );
                }
                vec![TokenTree::Token(SyntaxKind::Ident, SmolStr::from(result))]
            }
            BuiltinMacro::Stringify => {
                // stringify!(expr) returns the source code of expr as a string literal,
                // with spaces between tokens.
                let args_tt = flatten_token_tree(args_node);
                // Strip outer parentheses (macro call syntax delimiters)
                let inner = if args_tt.len() == 1 {
                    if let TokenTree::Group(SyntaxKind::LParen, inner, SyntaxKind::RParen) =
                        &args_tt[0]
                    {
                        inner.as_slice()
                    } else {
                        args_tt.as_slice()
                    }
                } else if args_tt.len() >= 2 {
                    let first_is_lparen =
                        matches!(&args_tt[0], TokenTree::Token(SyntaxKind::LParen, _));
                    let last_is_rparen = matches!(
                        args_tt.last(),
                        Some(TokenTree::Token(SyntaxKind::RParen, _))
                    );
                    if first_is_lparen && last_is_rparen {
                        &args_tt[1..args_tt.len().saturating_sub(1)]
                    } else {
                        args_tt.as_slice()
                    }
                } else {
                    args_tt.as_slice()
                };
                let stringified = stringify_token_trees(inner);
                // Escape backslashes and quotes for string literal representation
                let escaped = stringified.replace('\\', "\\\\").replace('"', "\\\"");
                let lit = SmolStr::from(format!("\"{escaped}\""));
                vec![TokenTree::Token(SyntaxKind::StringLit, lit)]
            }
            BuiltinMacro::Format => {
                fn tt_tok(k: SyntaxKind, t: &str) -> TokenTree {
                    TokenTree::Token(k, SmolStr::from(t))
                }
                fn tt_paren(inner: Vec<TokenTree>) -> TokenTree {
                    TokenTree::Group(SyntaxKind::LParen, inner, SyntaxKind::RParen)
                }
                fn take_fmt(tokens: &[TokenTree]) -> Option<(String, &[TokenTree])> {
                    match tokens.split_first() {
                        Some((TokenTree::Token(SyntaxKind::StringLit, text), rest)) => {
                            Some((text.trim_matches('"').to_string(), rest))
                        }
                        Some((TokenTree::Token(SyntaxKind::Ident, name), rest))
                            if name == "concat" =>
                        {
                            let rest = match rest.split_first() {
                                Some((TokenTree::Token(SyntaxKind::Bang, _), r)) => r,
                                _ => return None,
                            };
                            let (group, rest) = match rest.split_first() {
                                Some((TokenTree::Group(_, inner, _), r)) => (inner, r),
                                _ => return None,
                            };
                            let mut combined = String::new();
                            for t in group {
                                if let TokenTree::Token(SyntaxKind::StringLit, txt) = t {
                                    combined.push_str(txt.trim_matches('"'));
                                }
                            }
                            Some((combined, rest))
                        }
                        _ => None,
                    }
                }
                fn emit_push_str(out: &mut Vec<TokenTree>, arg: Vec<TokenTree>) {
                    out.push(tt_tok(SyntaxKind::Ident, "__glyim_fmt"));
                    out.push(tt_tok(SyntaxKind::Dot, "."));
                    out.push(tt_tok(SyntaxKind::Ident, "push_str"));
                    out.push(tt_paren(arg));
                    out.push(tt_tok(SyntaxKind::Semicolon, ";"));
                }
                fn try_interp(inner: &[TokenTree]) -> Option<Vec<TokenTree>> {
                    // §3.5.37: loop over every `{}` substitution.
                    let (fmt, rest) = take_fmt(inner)?;
                    if !fmt.contains("{}") {
                        return None;
                    }
                    if rest.is_empty() {
                        return None;
                    }
                    let mut fmt_remaining: String = fmt;
                    let mut rest_vec: Vec<TokenTree> = rest.to_vec();
                    let mut out: Vec<TokenTree> = vec![tt_tok(SyntaxKind::LBrace, "{")];
                    out.push(tt_tok(SyntaxKind::KwLet, "let"));
                    out.push(tt_tok(SyntaxKind::KwMut, "mut"));
                    out.push(tt_tok(SyntaxKind::Ident, "__glyim_fmt"));
                    out.push(tt_tok(SyntaxKind::Eq, "="));
                    out.push(tt_tok(SyntaxKind::Ident, "String"));
                    out.push(tt_tok(SyntaxKind::ColonColon, "::"));
                    out.push(tt_tok(SyntaxKind::Ident, "new"));
                    out.push(tt_paren(Vec::new()));
                    out.push(tt_tok(SyntaxKind::Semicolon, ";"));
                    while let Some(open) = fmt_remaining.find("{}") {
                        let before = fmt_remaining[..open].to_string();
                        let after = fmt_remaining[open + 2..].to_string();
                        if before.contains('{') || before.contains('}') {
                            return None;
                        }
                        if !before.is_empty() {
                            emit_push_str(
                                &mut out,
                                vec![tt_tok(SyntaxKind::StringLit, &format!("\"{before}\""))],
                            );
                        }
                        if matches!(
                            rest_vec.first(),
                            Some(TokenTree::Token(SyntaxKind::Comma, _))
                        ) {
                            rest_vec.remove(0);
                        }
                        let mut depth = 0i32;
                        let mut split_idx = rest_vec.len();
                        for (i, tt) in rest_vec.iter().enumerate() {
                            match tt {
                                TokenTree::Token(
                                    SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace,
                                    _,
                                ) => depth += 1,
                                TokenTree::Token(
                                    SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace,
                                    _,
                                ) => depth -= 1,
                                TokenTree::Token(SyntaxKind::Comma, _) if depth == 0 => {
                                    split_idx = i;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        let arg: Vec<TokenTree> = rest_vec.drain(..split_idx).collect();
                        if arg.is_empty() {
                            return None;
                        }
                        let mut arg_toks: Vec<TokenTree> = arg;
                        arg_toks.push(tt_tok(SyntaxKind::Dot, "."));
                        arg_toks.push(tt_tok(SyntaxKind::Ident, "to_string"));
                        arg_toks.push(tt_paren(Vec::new()));
                        arg_toks.push(tt_tok(SyntaxKind::Dot, "."));
                        arg_toks.push(tt_tok(SyntaxKind::Ident, "as_str"));
                        arg_toks.push(tt_paren(Vec::new()));
                        emit_push_str(&mut out, arg_toks);
                        fmt_remaining = after;
                    }
                    if !fmt_remaining.is_empty() {
                        if fmt_remaining.contains('{') || fmt_remaining.contains('}') {
                            return None;
                        }
                        emit_push_str(
                            &mut out,
                            vec![tt_tok(
                                SyntaxKind::StringLit,
                                &format!("\"{fmt_remaining}\""),
                            )],
                        );
                    }
                    if matches!(
                        rest_vec.first(),
                        Some(TokenTree::Token(SyntaxKind::Comma, _))
                    ) {
                        rest_vec.remove(0);
                    }
                    if !rest_vec.is_empty() {
                        return None;
                    }
                    out.push(tt_tok(SyntaxKind::Ident, "__glyim_fmt"));
                    out.push(tt_tok(SyntaxKind::RBrace, "}"));
                    Some(out)
                }

                let args_tt = flatten_token_tree(args_node);
                let mut inner: &[TokenTree] = &args_tt;
                if matches!(inner.first(), Some(TokenTree::Token(SyntaxKind::LParen, _))) {
                    inner = &inner[1..];
                }
                if matches!(inner.last(), Some(TokenTree::Token(SyntaxKind::RParen, _))) {
                    inner = &inner[..inner.len() - 1];
                }
                if let Some(tokens) = try_interp(inner) {
                    tokens
                } else {
                    fn collect(tts: &[TokenTree], lits: &mut Vec<String>, has_interp: &mut bool) {
                        for tt in tts {
                            match tt {
                                TokenTree::Token(SyntaxKind::StringLit, text) => {
                                    let s = text.trim_matches('"');
                                    if s.contains('{') {
                                        *has_interp = true;
                                        return;
                                    }
                                    lits.push(s.to_string());
                                }
                                TokenTree::Group(_, inner2, _) => {
                                    collect(inner2, lits, has_interp);
                                    if *has_interp {
                                        return;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    let mut lits = Vec::new();
                    let mut has_interp = false;
                    collect(&args_tt, &mut lits, &mut has_interp);
                    if !has_interp && !lits.is_empty() {
                        vec![TokenTree::Token(
                            SyntaxKind::StringLit,
                            SmolStr::from(format!("\"{}\"", lits.concat())),
                        )]
                    } else {
                        vec![TokenTree::Token(
                            SyntaxKind::StringLit,
                            SmolStr::from("\"\""),
                        )]
                    }
                }
            }
            BuiltinMacro::Vec => {
                // `vec![a, b, c]` → `[a, b, c]`.
                //
                // The args are one `Group(LBracket, [elem, Comma, elem, ...], RBracket)`
                // because `flatten_token_tree` preserves the delimiter structure.
                // The PRE-FIX code matched only `TokenTree::Token`, so the Group
                // never matched, every inner element was skipped, and the
                // expansion collapsed to `[]`. That was a silent miscompile:
                // `vec![1,2,3].len()` returned 0, and `let v = vec![1,2,3];
                // v.iter()` failed because `[]` had an unresolved element type.
                //
                // Recursive flatten: unwrap the outer `[...]` group, splice in
                // its inner tokens (which already carry the commas), and wrap
                // with `[`/`]`. Empty `vec![]` still produces `[]`.
                fn splice_tokens(tt: &TokenTree, out: &mut Vec<TokenTree>) {
                    match tt {
                        TokenTree::Token(kind, text) => {
                            out.push(TokenTree::Token(*kind, text.clone()));
                        }
                        TokenTree::Group(_, inner, _) => {
                            for it in inner {
                                splice_tokens(it, out);
                            }
                        }
                        TokenTree::DollarCrate => {
                            out.push(TokenTree::DollarCrate);
                        }
                    }
                }
                // IMPORTANT: `flatten_token_tree(args_node)` returns the args
                // **including** the outer `[` ... `]` delimiters (the parser
                // wraps the whole token tree in a `TokenTree` node whose first
                // and last direct children are the brackets). The pre-fix code
                // pushed its own `[`/`]` on top, so the expansion was
                // `[[1,2,3]]` — an array-of-one-array. That silently
                // miscompiled `vec![1,2,3].len()` to 1 and gave
                // `let v = vec![1,2,3]; for x in v` an element type of
                // `[?; _]` instead of `i32`.
                //
                // Correct behaviour: splice the flattened args verbatim into
                // `out` (recursively unwrapping any inner Groups), preserving
                // the original brackets and the commas between elements.
                let args_tt = flatten_token_tree(args_node);
                let mut out: Vec<TokenTree> = Vec::new();
                for tt in &args_tt {
                    splice_tokens(tt, &mut out);
                }
                out
            }
            BuiltinMacro::Matches => {
                // T084-PATCHED [MAC-6]: previous expansion always returned
                // `true`, ignoring the scrutinee and pattern. Emit a real
                // `match (<e>) { <pat> => true, _ => false }`.
                let args_tt = flatten_token_tree(args_node);
                let inner = Self::extract_paren_args(&args_tt);
                let (scrut, rest) = Self::split_top_level_comma(&inner);
                let (pat, _trailing) = Self::split_top_level_comma(&rest);

                let mut match_body: Vec<TokenTree> = Vec::new();
                match_body.push(TokenTree::Token(
                    SyntaxKind::KwMatch,
                    SmolStr::from("match"),
                ));
                match_body.push(TokenTree::Group(
                    SyntaxKind::LParen,
                    scrut,
                    SyntaxKind::RParen,
                ));
                let mut arms: Vec<TokenTree> = Vec::new();
                arms.extend(pat);
                arms.push(TokenTree::Token(SyntaxKind::FatArrow, SmolStr::from("=>")));
                arms.push(TokenTree::Token(SyntaxKind::KwTrue, SmolStr::from("true")));
                arms.push(TokenTree::Token(SyntaxKind::Comma, SmolStr::from(",")));
                arms.push(TokenTree::Token(SyntaxKind::Underscore, SmolStr::from("_")));
                arms.push(TokenTree::Token(SyntaxKind::FatArrow, SmolStr::from("=>")));
                arms.push(TokenTree::Token(
                    SyntaxKind::KwFalse,
                    SmolStr::from("false"),
                ));
                match_body.push(TokenTree::Group(
                    SyntaxKind::LBrace,
                    arms,
                    SyntaxKind::RBrace,
                ));
                vec![TokenTree::Group(
                    SyntaxKind::LBrace,
                    match_body,
                    SyntaxKind::RBrace,
                )]
            }
            BuiltinMacro::Print => {
                // print! / println! / eprint! / eprintln! → `()`.
                vec![
                    TokenTree::Token(SyntaxKind::LParen, SmolStr::from("(")),
                    TokenTree::Token(SyntaxKind::RParen, SmolStr::from(")")),
                ]
            }
            BuiltinMacro::Panic => {
                // panic!(..) → `loop {}`.
                vec![
                    TokenTree::Token(SyntaxKind::KwLoop, SmolStr::from("loop")),
                    TokenTree::Token(SyntaxKind::LBrace, SmolStr::from("{")),
                    TokenTree::Token(SyntaxKind::RBrace, SmolStr::from("}")),
                ]
            }
            BuiltinMacro::Assert => {
                // T084-PATCHED [MAC-6]: previous expansion produced `()`, so
                // assert!/assert_eq!/assert_ne! silently discarded both the
                // condition and any side effects inside it. Emit
                // `{ if !(<cond>) { loop {} } }` and dispatch on the macro
                // name to build the right condition.
                let args_tt = flatten_token_tree(args_node);
                let inner = Self::extract_paren_args(&args_tt);
                let macro_name = self.interner.resolve(name).to_string();
                let cond_tokens: Vec<TokenTree> = match macro_name.as_str() {
                    "assert" | "debug_assert" => {
                        let (cond, _msg) = Self::split_top_level_comma(&inner);
                        cond
                    }
                    "assert_eq" | "debug_assert_eq" => {
                        let (a, rest) = Self::split_top_level_comma(&inner);
                        let (b, _msg) = Self::split_top_level_comma(&rest);
                        Self::build_binop_expr(a, SyntaxKind::EqEq, "==", b)
                    }
                    "assert_ne" | "debug_assert_ne" => {
                        let (a, rest) = Self::split_top_level_comma(&inner);
                        let (b, _msg) = Self::split_top_level_comma(&rest);
                        Self::build_binop_expr(a, SyntaxKind::BangEq, "!=", b)
                    }
                    _ => inner,
                };
                Self::build_assert_fail_guard(cond_tokens)
            }
            BuiltinMacro::Write => {
                // write!(..) / writeln!(..) → `Result::Ok(())`.
                vec![
                    TokenTree::Token(SyntaxKind::Ident, SmolStr::from("Result")),
                    TokenTree::Token(SyntaxKind::ColonColon, SmolStr::from("::")),
                    TokenTree::Token(SyntaxKind::Ident, SmolStr::from("Ok")),
                    TokenTree::Token(SyntaxKind::LParen, SmolStr::from("(")),
                    TokenTree::Token(SyntaxKind::LParen, SmolStr::from("(")),
                    TokenTree::Token(SyntaxKind::RParen, SmolStr::from(")")),
                    TokenTree::Token(SyntaxKind::RParen, SmolStr::from(")")),
                ]
            }
        };
        let expanded_green =
            self.build_expansion_green(&expanded_trees, call_site, _depth, name, true);
        (Some(expanded_green), Vec::new())
    }

    fn build_expansion_green(
        &mut self,
        trees: &[TokenTree],
        call_site: Span,
        _depth: u32,
        name: Name,
        is_builtin: bool,
    ) -> GreenNode {
        let kind = if is_builtin {
            ExpnKind::Builtin { name }
        } else {
            ExpnKind::MacroRules { name }
        };
        let expn_id = self.hygiene.push_expansion(ExpnData {
            expn_id: glyim_span::ExpnId::ROOT,
            parent: glyim_span::ExpnId::ROOT,
            kind,
            call_site,
            def_site: call_site,
            transparency: Transparency::SemiTransparent,
        });

        let mark = Mark {
            expn_id,
            transparency: Transparency::SemiTransparent,
        };

        let mut builder = rowan::GreenNodeBuilder::new();
        // Wrap expansion tokens in a synthetic SourceFile node so the tree is balanced
        builder.start_node(GlyimLang::kind_to_raw(SyntaxKind::SourceFile));
        // Track the previously emitted token's text so we can insert a
        // separating `Whitespace` token wherever two adjacent tokens would
        // otherwise fuse when the expansion is re-lexed. `expand_node_recursive`
        // reconstructs source text via `temp_root.text()` and re-parses it, so
        // `let` immediately followed by `_` became the single identifier
        // `let_` -> `[T0001] unresolved name 'let_'`.
        let mut prev: Option<SmolStr> = None;
        for tree in trees {
            self.build_token_tree_green(tree, &mut builder, &mark, &mut prev);
        }
        builder.finish_node();
        builder.finish()
    }

    fn build_token_tree_green(
        &self,
        tree: &TokenTree,
        builder: &mut rowan::GreenNodeBuilder,
        _mark: &Mark,
        prev: &mut Option<SmolStr>,
    ) {
        match tree {
            TokenTree::Token(kind, text) => {
                self.emit_token(*kind, text.as_str(), builder, prev);
            }
            TokenTree::Group(delim_open, children, delim_close) => {
                self.emit_token(*delim_open, delim_token_text(*delim_open), builder, prev);
                for child in children {
                    self.build_token_tree_green(child, builder, _mark, prev);
                }
                self.emit_token(*delim_close, delim_token_text(*delim_close), builder, prev);
            }
            TokenTree::DollarCrate => {
                self.emit_token(SyntaxKind::KwCrate, "crate", builder, prev);
            }
        }
    }

    /// Emit one token into the expansion builder, inserting a `Whitespace`
    /// separator first if leaving it adjacent to `prev` would change how the
    /// reconstructed source text lexes (HIR-2 e2e fallout). The expansion is
    /// re-parsed via `temp_root.text()` in `expand_node_recursive`, so token
    /// boundaries must survive the text round-trip.
    fn emit_token(
        &self,
        kind: SyntaxKind,
        text: &str,
        builder: &mut rowan::GreenNodeBuilder,
        prev: &mut Option<SmolStr>,
    ) {
        if let Some(prev_text) = prev.as_deref()
            && token_boundary_needs_space(prev_text, text)
        {
            builder.token(GlyimLang::kind_to_raw(SyntaxKind::Whitespace), " ");
        }
        builder.token(GlyimLang::kind_to_raw(kind), text);
        *prev = Some(SmolStr::from(text));
    }

    fn file_id_from_node(&self, _node: &SyntaxNode) -> FileId {
        self.current_file
    }

    fn span_from_node(&self, node: &SyntaxNode) -> Span {
        let range = node.text_range();
        Span::range(
            self.file_id_from_node(node),
            ByteIdx::from_usize(u32::from(range.start()) as usize),
            ByteIdx::from_usize(u32::from(range.end()) as usize),
            SyntaxContext::ROOT,
        )
    }

    /// Compute the 1-based (line, column) of a span's start, using the real
    /// source text from the VFS when available. Falls back to a heuristic
    /// (`lo / 80`, `lo % 80`) for call sites without a VFS/source.
    fn line_col_of(&self, span: Span) -> (u32, u32) {
        if let Some(vfs) = self.vfs
            && let Some(src) = vfs.file_content(span.file())
        {
            let offset = span.lo().to_usize();
            let mut line = 1u32;
            let mut col = 1u32;
            for (i, ch) in src.char_indices() {
                if i >= offset {
                    break;
                }
                if ch == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
            }
            return (line, col);
        }
        // Fallback heuristic when no source is available.
        let lo = span.lo().to_raw();
        (
            lo.checked_div(80).unwrap_or(0).saturating_add(1),
            lo.checked_rem(80).unwrap_or(0).saturating_add(1),
        )
    }
}

/// Convert token trees to a string with deterministic spacing, approximating
/// real `macro_rules!` `stringify!`:
/// - single space between adjacent tokens,
/// - no space before `,`/`;`/`)`/`]`/`}`,
/// - no space after `(`/`[`/`{`,
/// - delimiters written as their literal characters.
///
/// This is intentionally NOT byte-exact to the original source (glyim's
/// `TokenTree` carries only `SyntaxKind` + text, not spans) — it matches
/// `stringify!`'s normalized output closely enough for production use.
/// Whether a single space must be inserted between two adjacent token texts so
/// that re-lexing their concatenation yields the same two tokens instead of a
/// different (fused) token.
///
/// Conservative and punctuation-aware: covers word/word fusion
/// (`let` + `_` -> `let_`, `1` + `2` -> `12`), `.` + digit (`x.5` -> float),
/// and every punctuation pair that would form a longer punctuator or the start
/// of a comment (`+`+`=` -> `+=`, `<`+`<` -> `<<`, `/`+`/` -> `//`, …).
fn token_boundary_needs_space(prev: &str, cur: &str) -> bool {
    let Some(last) = prev.chars().last() else {
        return false;
    };
    let Some(first) = cur.chars().next() else {
        return false;
    };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    if word(last) && word(first) {
        return true;
    }
    // `.` followed by a digit would lex as a float literal.
    if last == '.' && first.is_ascii_digit() {
        return true;
    }
    let mut two = String::with_capacity(2);
    two.push(last);
    two.push(first);
    matches!(
        two.as_str(),
        "++" | "--"
            | "<<"
            | ">>"
            | "<="
            | ">="
            | "=="
            | "!="
            | "&&"
            | "||"
            | "->"
            | "=>"
            | "::"
            | ".."
            | "+="
            | "-="
            | "*="
            | "/="
            | "%="
            | "&="
            | "|="
            | "^="
            | "//"
            | "/*"
            | "*/"
            | "#!"
    )
}

fn stringify_token_trees(trees: &[TokenTree]) -> String {
    // Flatten into an ordered list of leaf pieces (tokens + delimiter chars).
    let mut leaves: Vec<String> = Vec::new();
    fn flatten(trees: &[TokenTree], out: &mut Vec<String>) {
        for tree in trees {
            match tree {
                TokenTree::Token(_kind, text) => out.push(text.as_str().to_string()),
                TokenTree::Group(open, inner, close) => {
                    out.push(delim_char(*open).to_string());
                    flatten(inner, out);
                    out.push(delim_char(*close).to_string());
                }
                TokenTree::DollarCrate => out.push("$crate".to_string()),
            }
        }
    }
    flatten(trees, &mut leaves);

    let mut out = String::new();
    for (i, piece) in leaves.iter().enumerate() {
        if i > 0 && needs_space_before(&leaves[i - 1], piece) {
            out.push(' ');
        }
        out.push_str(piece);
    }
    out
}

/// Delimiter open/close char for a `SyntaxKind` (returns ' ' for non-delims).
fn delim_char(kind: SyntaxKind) -> char {
    match kind {
        SyntaxKind::LParen => '(',
        SyntaxKind::RParen => ')',
        SyntaxKind::LBrace => '{',
        SyntaxKind::RBrace => '}',
        SyntaxKind::LBracket => '[',
        SyntaxKind::RBracket => ']',
        _ => ' ',
    }
}

/// Spacing rule matching real `stringify!`: no space before a closing or
/// separator punctuation, no space after an opening punctuation, no space
/// after `#` (so `#[attr]` / `#![crate_attr]` stay fused), space everywhere
/// else.
fn needs_space_before(prev: &str, next: &str) -> bool {
    let next_closes = matches!(next, "," | ";" | ")" | "]" | "}");
    let prev_opens = matches!(prev, "(" | "[" | "{");
    let prev_hash = prev == "#";
    !(next_closes || prev_opens || prev_hash)
}

/// Strip the surrounding quotes from a string-literal token's text. Returns
/// the empty string for a malformed (unterminated) token shorter than the two
/// delimiters — slicing such a token with `[1..len-1]` panicked.
fn strip_string_quotes(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or("")
}

/// Recursively find the first string-literal token in a flattened token tree,
/// regardless of whether it is wrapped in a delimiter group. Used by `env!` /
/// `include!` whose argument may arrive as a bare `Token` or wrapped in a
/// `( ... )` group depending on the call path.
fn first_string_lit(trees: &[TokenTree]) -> Option<&str> {
    for tt in trees {
        match tt {
            TokenTree::Token(SyntaxKind::StringLit, text) => {
                return Some(strip_string_quotes(text.as_str()));
            }
            TokenTree::Group(_, inner, _) => {
                if let Some(s) = first_string_lit(inner) {
                    return Some(s);
                }
            }
            _ => {}
        }
    }
    None
}

fn delim_token_text(kind: SyntaxKind) -> &'static str {
    match kind {
        SyntaxKind::LParen => "(",
        SyntaxKind::RParen => ")",
        SyntaxKind::LBrace => "{",
        SyntaxKind::RBrace => "}",
        SyntaxKind::LBracket => "[",
        SyntaxKind::RBracket => "]",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_syntax::SyntaxKind;

    fn tok(text: &str) -> TokenTree {
        // Best-effort kind: punctuation vs identifier-like.
        let kind = match text {
            "(" => SyntaxKind::LParen,
            ")" => SyntaxKind::RParen,
            "[" => SyntaxKind::LBracket,
            "]" => SyntaxKind::RBracket,
            "{" => SyntaxKind::LBrace,
            "}" => SyntaxKind::RBrace,
            _ => SyntaxKind::Ident,
        };
        TokenTree::Token(kind, smol_str::SmolStr::from(text))
    }

    fn grp(open: SyntaxKind, inner: Vec<TokenTree>, close: SyntaxKind) -> TokenTree {
        TokenTree::Group(open, inner, close)
    }

    #[test]
    fn stringify_spaces_infix_operands() {
        // stringify!(1+2) -> "1 + 2"
        let trees = vec![tok("1"), tok("+"), tok("2")];
        assert_eq!(stringify_token_trees(&trees), "1 + 2");
    }

    #[test]
    fn stringify_call_no_space_around_parens_or_comma() {
        // stringify!(foo(a, b)) -> "foo (a, b)" (space between callee and
        // `(`, none after `(`/before `,`/before `)` — per the documented rule).
        let trees = vec![
            tok("foo"),
            grp(
                SyntaxKind::LParen,
                vec![tok("a"), tok(","), tok("b")],
                SyntaxKind::RParen,
            ),
        ];
        assert_eq!(stringify_token_trees(&trees), "foo (a, b)");
    }

    #[test]
    fn needs_space_before_rules() {
        assert!(!needs_space_before("(", "x")); // no space after open
        assert!(!needs_space_before("x", ")")); // no space before close
        assert!(!needs_space_before("x", ",")); // no space before comma
        assert!(needs_space_before("1", "+")); // space between operands
    }
}
