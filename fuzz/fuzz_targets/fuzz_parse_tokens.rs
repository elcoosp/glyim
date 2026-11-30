#![no_main]
// Target 3 (plan M4.6 — "grammar-based lexer/parser fuzzing"): a
// *token-level* driver. Instead of mutating raw bytes, it assembles source
// text from a pool of Glyim grammar tokens (keywords, literals,
// punctuation) chosen by the fuzzer's bytes, so every input is a plausible
// token sequence rather than random noise. Invariants checked per input:
//   1. parse() must not panic (libFuzzer catches any panic),
//   2. the produced CST must round-trip to the exact input text
//      (losslessness is Rowan's core contract).

use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;

static PANIC_HOOK: OnceLock<()> = OnceLock::new();

fn install_hook() {
    PANIC_HOOK.get_or_init(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            eprintln!("PANIC — see /tmp/glyim-fuzz-last-tokens.g");
            default_hook(info);
        }));
    });
}

/// The grammar-token pool: keyword fragments, identifier shapes, literals
/// and punctuation the Glyim grammar is built from. Token-level fuzzing
/// explores "plausible token sequences" — the state space byte mutation
/// reaches only rarely.
const TOKENS: &[&str] = &[
    "fn", "let", "mut", "struct", "enum", "impl", "trait", "match", "if", "else", "while",
    "loop", "for", "in", "return", "self", "pub", "use", "mod", "const", "static", "async",
    "await", "move", "dyn", "where", "as", "true", "false", "i32", "u8", "f64", "str", "Vec",
    "Option", "Some", "None", "main", "x", "y", "foo", "bar", "0", "1", "42", "0x10", "1.5",
    "\"lit\"", "'a'", "(", ")", "{", "}", "[", "]", ",", ";", ":", "::", "->", "=>", "=", "+",
    "-", "*", "/", "%", "==", "!=", "<", ">", "<=", ">=", "&&", "||", "!", "&", "|", "?", ".",
    "#", "@", "$", "~", "^", "\n",
];

fuzz_target!(|data: &[u8]| {
    install_hook();
    if data.is_empty() {
        return;
    }
    // The fuzzer's bytes drive token *selection*; the corpus is bounded so
    // the budget goes to structure, not to gigantic files.
    let token_count = (data.len()).min(256);
    let mut src = String::with_capacity(token_count * 4);
    for (i, byte) in data.iter().take(token_count).enumerate() {
        let token = TOKENS[usize::from(*byte) % TOKENS.len()];
        src.push_str(token);
        // Separate adjacent word tokens so they stay distinct tokens (the
        // lexer would otherwise merge `fnx` into one identifier).
        let next = data[(i + 1) % data.len()];
        if (token.as_bytes().last().is_some_and(|c| c.is_ascii_alphanumeric())
            && next as usize % TOKENS.len() < 39)
            || token == "\n"
        {
            src.push(' ');
        }
    }
    let _ = std::fs::write("/tmp/glyim-fuzz-last-tokens.g", &src);
    let parsed = glyim_frontend::parse_to_syntax(&src, glyim_span::FileId::from_usize(0));
    let rendered = parsed.root.to_string();
    assert_eq!(
        rendered, src,
        "CST round-trip mismatch: the parser rewrote the token-level input"
    );
});
