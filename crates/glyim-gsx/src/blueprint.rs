//! Blueprint: the static skeleton encoded as a flat `u32` op array + string
//! table (design doc §6.1, finding F10).
//!
//! F10: `MirConst` has no aggregate constants (`Int, Uint, FloatBits, Bool,
//! Char, String, Unit, Fn, ConstRef, StaticRef`), so the Blueprint must be
//! storable in a `static` using **only integer arrays** — hence a flat `u32`
//! op array plus a string table, not a tree of rich constants.
//!
//! Ops (§6.1): `Create(tag) / StaticProp(id, strid) / Text(strid) / Enter /
//! Leave / SlotMarker(i)`.
//!
//! Word layout: op tag in the top 3 bits, payload in the low 29 bits.
//! `StaticProp` packs `prop_id:14 | string_id:15` into the payload.
//!
//! `mount` = `host.instantiate(&BLUEPRINT)` — one bulk call (G1): DOM maps to
//! template clone, native to a prebuilt retained subtree. A fully static
//! subtree has no slots, no patch code, and nothing is ever visited again
//! (§6.2, G2).

use std::fmt::Write as _;

/// Why a [`Blueprint`] cannot be spliced into codegen as a static.
///
/// The driver slice (§5 step 0 of `docs/design/gsx-implementation.md`) must
/// consume only validated blueprints: every check here is over the raw
/// `u32` words, because the lossy [`Blueprint::decode`] maps unknown tags
/// to `Leave` and would hide exactly the corruption this rejects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlueprintError {
    /// Op word `index` carries tag `tag`, which is not a known `BpOp`.
    UnknownTag {
        /// Word index in `ops`.
        index: usize,
        /// The unrecognised 3-bit tag.
        tag: u32,
    },
    /// Op word `index` references string `id`, outside the string table.
    StringIdOutOfRange {
        /// Word index in `ops`.
        index: usize,
        /// The out-of-range string id.
        id: u32,
    },
    /// `Leave` at word `index` with no matching `Enter`.
    UnbalancedLeave {
        /// Word index in `ops`.
        index: usize,
    },
    /// The op array ends with `depth` unclosed `Enter`s.
    UnclosedEnter {
        /// Number of unclosed `Enter`s at end of array.
        depth: usize,
    },
    /// Static-source prefix is not a valid Rust identifier prefix.
    InvalidPrefix,
}

impl std::fmt::Display for BlueprintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlueprintError::UnknownTag { index, tag } => {
                write!(f, "blueprint op {index}: unknown tag {tag}")
            }
            BlueprintError::StringIdOutOfRange { index, id } => {
                write!(f, "blueprint op {index}: string id {id} out of range")
            }
            BlueprintError::UnbalancedLeave { index } => {
                write!(f, "blueprint op {index}: Leave without Enter")
            }
            BlueprintError::UnclosedEnter { depth } => {
                write!(f, "blueprint ends with {depth} unclosed Enter(s)")
            }
            BlueprintError::InvalidPrefix => {
                write!(f, "invalid static prefix (need [A-Za-z_][A-Za-z0-9_]*)")
            }
        }
    }
}

impl std::error::Error for BlueprintError {}

/// One blueprint op, decoded form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BpOp {
    /// `Create(tag_id)` — create the host node for a dialect element.
    Create(u32),
    /// `StaticProp(prop_id, string_id)` — a constant attribute.
    StaticProp(u32, u32),
    /// `Text(string_id)` — a static text child.
    Text(u32),
    /// `Enter` — descend into the element's children.
    Enter,
    /// `Leave` — ascend.
    Leave,
    /// `SlotMarker(slot_index)` — the mount point of dynamic slot `i`
    /// (filled once at mount; patched later by MSPs).
    SlotMarker(u32),
}

const TAG_OP_CREATE: u32 = 0;
const TAG_OP_STATIC_PROP: u32 = 1;
const TAG_OP_TEXT: u32 = 2;
const TAG_OP_ENTER: u32 = 3;
const TAG_OP_LEAVE: u32 = 4;
const TAG_OP_SLOT_MARKER: u32 = 5;
const OP_BITS: u32 = 3;
const PAYLOAD_MASK: u32 = (1 << (32 - OP_BITS)) - 1;

/// The static skeleton of one view: ops + string table (§6.1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Blueprint {
    /// Flat op array (rodata-shaped; storable as `static OPS: [u32; N]`).
    pub ops: Vec<u32>,
    /// String table (`static STRS: [&str; N]`).
    pub strings: Vec<String>,
}

impl Blueprint {
    /// Encode one op into the array.
    pub fn push_op(&mut self, op: BpOp) {
        let word = match op {
            BpOp::Create(tag) => encode(TAG_OP_CREATE, tag),
            BpOp::StaticProp(prop, s) => {
                debug_assert!(
                    prop < (1 << 14) && s < (1 << 15),
                    "StaticProp field overflow"
                );
                encode(TAG_OP_STATIC_PROP, (prop << 15) | s)
            }
            BpOp::Text(s) => encode(TAG_OP_TEXT, s),
            BpOp::Enter => encode(TAG_OP_ENTER, 0),
            BpOp::Leave => encode(TAG_OP_LEAVE, 0),
            BpOp::SlotMarker(i) => encode(TAG_OP_SLOT_MARKER, i),
        };
        self.ops.push(word);
    }

    /// Intern a string; returns its id (deduplicated).
    pub fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.strings.iter().position(|x| x == s) {
            return i as u32;
        }
        self.strings.push(s.to_string());
        (self.strings.len() - 1) as u32
    }

    /// Decode all ops.
    ///
    /// Lossy legacy form: unknown tags decode as `Leave` (see
    /// [`decode_word`]). Code that splices a blueprint into codegen must
    /// use [`Blueprint::decode_checked`] / [`Blueprint::validate`] instead.
    pub fn decode(&self) -> Vec<BpOp> {
        self.ops.iter().map(|&w| decode_word(w)).collect()
    }

    /// Decode all ops, rejecting unknown tags instead of guessing.
    pub fn decode_checked(&self) -> Result<Vec<BpOp>, BlueprintError> {
        self.ops
            .iter()
            .enumerate()
            .map(|(index, &w)| {
                decode_word_checked(w).ok_or(BlueprintError::UnknownTag {
                    index,
                    tag: w >> (32 - OP_BITS),
                })
            })
            .collect()
    }

    /// Validate the raw words for splicing into codegen as statics:
    /// known tags, string ids in range, `Enter`/`Leave` balanced.
    pub fn validate(&self) -> Result<(), BlueprintError> {
        let mut depth: usize = 0;
        for (index, &w) in self.ops.iter().enumerate() {
            let Some(op) = decode_word_checked(w) else {
                return Err(BlueprintError::UnknownTag {
                    index,
                    tag: w >> (32 - OP_BITS),
                });
            };
            match op {
                BpOp::StaticProp(_, sid) | BpOp::Text(sid) => {
                    if sid as usize >= self.strings.len() {
                        return Err(BlueprintError::StringIdOutOfRange { index, id: sid });
                    }
                }
                BpOp::Enter => depth += 1,
                BpOp::Leave => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or(BlueprintError::UnbalancedLeave { index })?;
                }
                BpOp::Create(_) | BpOp::SlotMarker(_) => {}
            }
        }
        if depth != 0 {
            return Err(BlueprintError::UnclosedEnter { depth });
        }
        Ok(())
    }

    /// Emit the blueprint as Rust statics (`<prefix>_OPS: [u32; N]`,
    /// `<prefix>_STRS: [&str; M]`, `<prefix>_SLOT_COUNT`) — the F10 shape
    /// the comments on [`Blueprint::ops`] promise, for the driver to
    /// splice into codegen. Validates first; `prefix` must be a valid
    /// identifier prefix and is used verbatim.
    pub fn to_static_source(&self, prefix: &str) -> Result<String, BlueprintError> {
        self.validate()?;
        let mut chars = prefix.chars();
        let prefix_ok = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !prefix_ok {
            return Err(BlueprintError::InvalidPrefix);
        }
        let mut out = String::new();
        let _ = writeln!(
            out,
            "// Glyim GSX blueprint: {} ops, {} strings, {} slots (F10 statics).",
            self.ops.len(),
            self.strings.len(),
            self.slot_count()
        );
        let _ = write!(out, "static {prefix}_OPS: [u32; {}] = [", self.ops.len());
        for (i, w) in self.ops.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "0x{w:08x}");
        }
        out.push_str("];\n");
        let _ = write!(
            out,
            "static {prefix}_STRS: [&str; {}] = [",
            self.strings.len()
        );
        for (i, s) in self.strings.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{s:?}");
        }
        out.push_str("];\n");
        let _ = writeln!(
            out,
            "static {prefix}_SLOT_COUNT: u32 = {};",
            self.slot_count()
        );
        Ok(out)
    }

    /// True when the skeleton has no dynamic holes at all (§6.2: fully
    /// static subtree → nothing is ever visited again).
    pub fn is_fully_static(&self) -> bool {
        !self
            .ops
            .iter()
            .any(|&w| matches!(decode_word(w), BpOp::SlotMarker(_)))
    }

    /// Count of slot markers.
    pub fn slot_count(&self) -> usize {
        self.ops
            .iter()
            .filter(|&&w| matches!(decode_word(w), BpOp::SlotMarker(_)))
            .count()
    }

    /// Debug print: `Create(0) Text("…") Enter …` with strings inlined.
    pub fn print(&self) -> String {
        let mut out = String::new();
        for op in self.decode() {
            match op {
                BpOp::Create(t) => {
                    let _ = write!(out, "Create({t}) ");
                }
                BpOp::StaticProp(p, s) => {
                    let tag = self
                        .strings
                        .get(s as usize)
                        .map(|x| x.as_str())
                        .unwrap_or("?");
                    let _ = write!(out, "StaticProp({p}, {tag:?}) ");
                }
                BpOp::Text(s) => {
                    let txt = self
                        .strings
                        .get(s as usize)
                        .map(|x| x.as_str())
                        .unwrap_or("?");
                    let _ = write!(out, "Text({txt:?}) ");
                }
                BpOp::Enter => out.push_str("Enter "),
                BpOp::Leave => out.push_str("Leave "),
                BpOp::SlotMarker(i) => {
                    let _ = write!(out, "SlotMarker({i}) ");
                }
            }
        }
        out.trim_end().to_string()
    }
}

fn encode(tag: u32, payload: u32) -> u32 {
    debug_assert!(payload <= PAYLOAD_MASK, "blueprint payload overflow");
    (tag << (32 - OP_BITS)) | (payload & PAYLOAD_MASK)
}

fn decode_word_checked(w: u32) -> Option<BpOp> {
    let tag = w >> (32 - OP_BITS);
    let rest = w & PAYLOAD_MASK;
    match tag {
        TAG_OP_CREATE => Some(BpOp::Create(rest)),
        TAG_OP_STATIC_PROP => {
            let prop = rest >> 15;
            let s = rest & ((1 << 15) - 1);
            Some(BpOp::StaticProp(prop, s))
        }
        TAG_OP_TEXT => Some(BpOp::Text(rest)),
        TAG_OP_ENTER => Some(BpOp::Enter),
        TAG_OP_LEAVE => Some(BpOp::Leave),
        TAG_OP_SLOT_MARKER => Some(BpOp::SlotMarker(rest)),
        _ => None,
    }
}

fn decode_word(w: u32) -> BpOp {
    let tag = w >> (32 - OP_BITS);
    let rest = w & PAYLOAD_MASK;
    match tag {
        TAG_OP_CREATE => BpOp::Create(rest),
        TAG_OP_STATIC_PROP => {
            let prop = rest >> 15;
            let s = rest & ((1 << 15) - 1);
            BpOp::StaticProp(prop, s)
        }
        TAG_OP_TEXT => BpOp::Text(rest),
        TAG_OP_ENTER => BpOp::Enter,
        TAG_OP_LEAVE => BpOp::Leave,
        TAG_OP_SLOT_MARKER => BpOp::SlotMarker(rest),
        _ => BpOp::Leave, // unreachable for well-formed arrays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §6.1: ops are exactly `Create / StaticProp / Text / Enter / Leave /
    /// SlotMarker`, encoded as a flat u32 array.
    #[test]
    fn op_roundtrip() {
        let mut bp = Blueprint::default();
        let s = bp.intern("hello");
        let s2 = bp.intern("hello"); // deduplicated
        assert_eq!(s, s2);
        bp.push_op(BpOp::Create(7));
        bp.push_op(BpOp::StaticProp(3, s));
        bp.push_op(BpOp::Text(s));
        bp.push_op(BpOp::Enter);
        bp.push_op(BpOp::SlotMarker(4));
        bp.push_op(BpOp::Leave);
        assert_eq!(
            bp.decode(),
            vec![
                BpOp::Create(7),
                BpOp::StaticProp(3, s),
                BpOp::Text(s),
                BpOp::Enter,
                BpOp::SlotMarker(4),
                BpOp::Leave,
            ]
        );
    }

    /// F10: the array is plain `u32`s — integer-array static, no rich
    /// aggregates.
    #[test]
    fn encoding_is_u32_only() {
        let mut bp = Blueprint::default();
        let s = bp.intern("Count");
        bp.push_op(BpOp::Create(1));
        bp.push_op(BpOp::Text(s));
        assert_eq!(bp.ops.len(), 2);
        assert_eq!(std::mem::size_of_val(bp.ops.as_slice()), 8);
    }

    /// §6.2: a fully static subtree has no `SlotMarker` — nothing is ever
    /// visited again.
    #[test]
    fn fully_static_detection() {
        let mut static_bp = Blueprint::default();
        let s = static_bp.intern("ok");
        static_bp.push_op(BpOp::Create(0));
        static_bp.push_op(BpOp::Text(s));
        assert!(static_bp.is_fully_static());
        assert_eq!(static_bp.slot_count(), 0);

        let mut dynamic_bp = Blueprint::default();
        dynamic_bp.push_op(BpOp::SlotMarker(0));
        assert!(!dynamic_bp.is_fully_static());
        assert_eq!(dynamic_bp.slot_count(), 1);
    }

    /// §8.1 cost model: "memory per static node: 0 bytes beyond the host node
    /// (skeleton lives in rodata)" — the skeleton is the op array + strings,
    /// nothing else.
    #[test]
    fn skeleton_size_is_ops_plus_strings() {
        let mut bp = Blueprint::default();
        let s = bp.intern("btn");
        bp.push_op(BpOp::Create(5));
        bp.push_op(BpOp::StaticProp(2, s));
        // The op array is the rodata: exactly 4 bytes per op, nothing else.
        assert_eq!(std::mem::size_of_val(bp.ops.as_slice()), bp.ops.len() * 4);
        // The string table is the only other allocation; no per-node objects.
        assert_eq!(bp.strings.len(), 1);
    }

    /// Readable disassembly for snapshot-style tests.
    #[test]
    fn print_is_readable() {
        let mut bp = Blueprint::default();
        let s = bp.intern("Hello");
        bp.push_op(BpOp::Create(9));
        bp.push_op(BpOp::Text(s));
        assert_eq!(bp.print(), "Create(9) Text(\"Hello\")");
    }

    /// Slot indices survive the u32 packing (29-bit payload).
    #[test]
    fn large_slot_indices_survive() {
        let mut bp = Blueprint::default();
        let idx: u32 = 1 << 24; // 16M slots — well within 29 bits
        bp.push_op(BpOp::SlotMarker(idx));
        assert_eq!(bp.decode(), vec![BpOp::SlotMarker(idx)]);
    }

    /// `StaticProp` field packing roundtrips both ids.
    #[test]
    fn static_prop_packing() {
        let mut bp = Blueprint::default();
        let s = bp.intern("x");
        bp.push_op(BpOp::StaticProp(0x3ff, s));
        assert_eq!(bp.decode(), vec![BpOp::StaticProp(0x3ff, s)]);
    }

    fn well_formed() -> Blueprint {
        let mut bp = Blueprint::default();
        let cls = bp.intern("counter");
        let txt = bp.intern("hi");
        bp.push_op(BpOp::Create(1));
        bp.push_op(BpOp::StaticProp(2, cls));
        bp.push_op(BpOp::Enter);
        bp.push_op(BpOp::Text(txt));
        bp.push_op(BpOp::SlotMarker(0));
        bp.push_op(BpOp::Leave);
        bp
    }

    /// Driver splice gate: an encode-shaped blueprint validates and its
    /// checked decode matches the lossy decode.
    #[test]
    fn validate_accepts_well_formed() {
        let bp = well_formed();
        assert_eq!(bp.validate(), Ok(()));
        assert_eq!(bp.decode_checked(), Ok(bp.decode()));
    }

    /// Unknown 3-bit tags (6, 7) are rejected, never silently `Leave`d.
    #[test]
    fn validate_rejects_unknown_tag() {
        let mut bp = well_formed();
        bp.ops.push(6 << 29);
        assert_eq!(
            bp.validate(),
            Err(BlueprintError::UnknownTag {
                index: bp.ops.len() - 1,
                tag: 6
            })
        );
        assert!(bp.decode_checked().is_err());
    }

    /// `Text`/`StaticProp` string ids must index the string table.
    #[test]
    fn validate_rejects_string_id_out_of_range() {
        let mut bp = Blueprint::default();
        bp.push_op(BpOp::Text(9));
        assert_eq!(
            bp.validate(),
            Err(BlueprintError::StringIdOutOfRange { index: 0, id: 9 })
        );
        let mut bp = Blueprint::default();
        bp.push_op(BpOp::StaticProp(1, 3));
        assert_eq!(
            bp.validate(),
            Err(BlueprintError::StringIdOutOfRange { index: 0, id: 3 })
        );
    }

    /// `Enter`/`Leave` must balance: neither underflow nor dangling depth.
    #[test]
    fn validate_rejects_unbalanced_enter_leave() {
        let mut bp = Blueprint::default();
        bp.push_op(BpOp::Leave);
        assert_eq!(
            bp.validate(),
            Err(BlueprintError::UnbalancedLeave { index: 0 })
        );

        let mut bp = Blueprint::default();
        bp.push_op(BpOp::Enter);
        bp.push_op(BpOp::Enter);
        bp.push_op(BpOp::Leave);
        assert_eq!(
            bp.validate(),
            Err(BlueprintError::UnclosedEnter { depth: 1 })
        );
    }

    /// F10 static emission: `[u32; N]` words + escaped string table;
    /// strings with quotes/newlines/`<>` cannot break out of the literal.
    #[test]
    fn static_source_emits_f10_statics() {
        let mut bp = Blueprint::default();
        let s = bp.intern("a\"b\n<c>");
        bp.push_op(BpOp::Create(7));
        bp.push_op(BpOp::Text(s));
        bp.push_op(BpOp::SlotMarker(2));
        let src = bp.to_static_source("BP").unwrap();
        let lines: Vec<&str> = src.lines().collect();
        assert_eq!(lines.len(), 4, "{src}");
        assert!(
            lines[1].starts_with("static BP_OPS: [u32; 3] = [0x"),
            "{src}"
        );
        assert!(lines[1].ends_with("];"), "{src}");
        assert_eq!(lines[2], "static BP_STRS: [&str; 1] = [\"a\\\"b\\n<c>\"];");
        assert_eq!(lines[3], "static BP_SLOT_COUNT: u32 = 1;");
    }

    /// Static emission refuses invalid blueprints and invalid prefixes
    /// rather than emitting spliced-in garbage.
    #[test]
    fn static_source_rejects_invalid_inputs() {
        let mut bp = Blueprint::default();
        bp.ops.push(7 << 29);
        assert!(matches!(
            bp.to_static_source("BP"),
            Err(BlueprintError::UnknownTag { .. })
        ));
        let bp = well_formed();
        for bad in ["", "9x", "a-b", "a b"] {
            assert_eq!(
                bp.to_static_source(bad),
                Err(BlueprintError::InvalidPrefix),
                "prefix {bad:?}"
            );
        }
        let empty = Blueprint::default().to_static_source("_E").unwrap();
        assert!(empty.contains("static _E_OPS: [u32; 0] = [];"), "{empty}");
        assert!(empty.contains("static _E_STRS: [&str; 0] = [];"), "{empty}");
    }
}
