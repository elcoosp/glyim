//! Textual MIR — the `.gmir` round-trippable format (plan §6 M5.7 / §5.3 CO-2).
//!
//! Plan acceptance line (M5.7): *"Textual MIR `.gmir` + `glyim-mir-opt` +
//! FileCheck-style tests; migrate pass unit tests to data-driven fixtures
//! (CO-2)"*. CO-2 states the governing property: *"parse(print(m)) == m
//! for 100% of fixtures and for random valid MIR."*
//!
//! Three faces:
//! - [`render_body`] prints a [`Body`] as line-oriented `.gmir` text;
//! - [`parse_body`] parses that text back into a `Body` (minting types
//!   into the caller's `TyCtxMut`);
//! - [`bodies_equal`] is the property's equality: **kind-wise structural
//!   equality** that decomposes `Ty`s through the shared context. Ty
//!   handles are arena-allocated (append-only `mk_ty`), so two mints of
//!   the same kind are equal as *kinds* but never as raw handles — the
//!   property `parse(print(m)) == m` is therefore answered through the
//!   kinds, never through handle identity.
//!
//! v1 grammar surface (everything the differential corpus needs):
//! primitives, refs/raw pointers/slices/arrays/tuples/ADTs/fn-defs/
//! closures/infer vars as types; `Int`/`Uint`/`FloatBits`/`Bool`/`Char`/
//! `Unit`/`Fn`/`ConstRef`/`StaticRef`/`Aggregate`/`Variant`/`SizeOf`/
//! `Error` constants; every statement kind; every terminator kind.
//! Documented v1 limitations, each rejected with a typed
//! [`TextError::Unsupported`] on BOTH faces (no silent data loss):
//! interner-bound payloads (`TyKind::Param`/`Bound`/`Projection`/
//! `Dynamic`/`Error`, `MirConstKind::String`/`VirtualMethod`, and any
//! non-empty `var_debug_info`), and spans (`.gmir` v1 is span-free —
//! spans re-parse as `Span::DUMMY`; position data belongs to the source
//! file, not the IR text; the schema-generated format of plan M5.6
//! carries it).

use std::fmt::Write as _;

use glyim_core::arena::IndexVec;
use glyim_core::def_id::{
    AdtId, ClosureId, ConstDefId, CrateId, DefId, FnDefId, LocalDefId, StaticDefId,
};
use glyim_core::primitives::{BinOp, FloatTy, IntTy, Mutability, UintTy, UnOp};
use glyim_span::Span;
use glyim_type::{Const, ConstKind, FieldIdx, GenericArg, Region, Ty, TyCtxMut, TyKind};

use crate::{
    AggregateKind, AssertMessage, BasicBlockData, BasicBlockIdx, Body, BorrowKind, CastKind,
    LocalDecl, LocalIdx, MirConst, MirConstKind, Operand, Place, ProjectionElem, Rvalue,
    SourceInfo, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, VariantIdx,
};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// The textual face's typed error: parse failures are positional,
/// unsupported payloads name the kind — never a panic (plan C4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextError {
    /// The text is not grammatical `.gmir` (line-indexed message).
    Parse(String),
    /// The body carries a payload the v1 grammar deliberately does not
    /// support (interner-bound kinds, non-empty debug info).
    Unsupported(String),
}

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(msg) => write!(f, ".gmir parse error: {msg}"),
            Self::Unsupported(what) => write!(f, ".gmir v1 unsupported payload: {what}"),
        }
    }
}

impl std::error::Error for TextError {}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Render `body` as `.gmir` text (kinds read through `ctx`).
pub fn render_body(body: &Body, ctx: &TyCtxMut) -> Result<String, TextError> {
    if !body.var_debug_info.is_empty() {
        return Err(TextError::Unsupported(format!(
            "var_debug_info ({} entries) — v1 is debug-info-free",
            body.var_debug_info.len()
        )));
    }
    let mut out = String::new();
    let return_ty_text = ty_text(body.return_ty, ctx)?;
    let _ = writeln!(
        out,
        "fn {} -> {} {{",
        def_id_text(body.owner),
        return_ty_text
    );
    let _ = writeln!(out, "args {}", body.arg_count);
    for (idx, local) in body.locals.iter_enumerated() {
        let ty = ty_text(local.ty, ctx)?;
        let mutability = match local.mutability {
            Mutability::Mut => "mut",
            Mutability::Not => "not",
        };
        let _ = writeln!(out, "local _{} {mutability} {ty}", idx.to_raw());
    }
    for (block_idx, block) in body.basic_blocks.iter_enumerated() {
        let _ = writeln!(out, "bb{} {{", block_idx.to_raw());
        for stmt in &block.statements {
            let _ = writeln!(out, "    {}", stmt_text(&stmt.kind, ctx)?);
        }
        let _ = writeln!(out, "    {}", terminator_text(&block.terminator.kind, ctx)?);
        let _ = writeln!(out, "}}");
    }
    let _ = writeln!(out, "}}");
    Ok(out)
}

fn def_id_text(def_id: DefId) -> String {
    format!("{}.{}", def_id.krate.to_raw(), def_id.local_id.to_raw())
}

fn stmt_text(kind: &StatementKind, ctx: &TyCtxMut) -> Result<String, TextError> {
    Ok(match kind {
        StatementKind::Assign(dest, rvalue) => {
            format!("{} := {}", place_text(dest), rvalue_text(rvalue, ctx)?)
        }
        StatementKind::StorageLive(local) => format!("storage_live {}", local.to_raw()),
        StatementKind::StorageDead(local) => format!("storage_dead {}", local.to_raw()),
        StatementKind::Nop => "nop".to_string(),
    })
}

fn terminator_text(kind: &TerminatorKind, ctx: &TyCtxMut) -> Result<String, TextError> {
    Ok(match kind {
        TerminatorKind::Goto { target } => format!("goto bb{}", target.to_raw()),
        TerminatorKind::SwitchInt {
            discr,
            switch_ty,
            targets,
        } => {
            let ty = ty_text(*switch_ty, ctx)?;
            let mut text = format!("switch {} {ty} [", operand_text(discr, ctx)?);
            for (value, bb) in targets.iter() {
                let _ = write!(text, " {value} bb{}", bb.to_raw());
            }
            let _ = write!(text, " ] else bb{}", targets.otherwise().to_raw());
            text
        }
        TerminatorKind::Return => "ret".to_string(),
        TerminatorKind::Unreachable => "unreachable".to_string(),
        TerminatorKind::Call {
            func,
            args,
            destination,
            target,
            cleanup,
        } => {
            let mut text = format!("call {} (", operand_text(func, ctx)?);
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    text.push_str(" ,");
                }
                let _ = write!(text, " {}", operand_text(arg, ctx)?);
            }
            let _ = write!(text, " ) -> {}", place_text(destination));
            match target {
                Some(bb) => {
                    let _ = write!(text, " continue bb{}", bb.to_raw());
                }
                None => text.push_str(" continue none"),
            }
            match cleanup {
                Some(bb) => {
                    let _ = write!(text, " cleanup bb{}", bb.to_raw());
                }
                None => text.push_str(" cleanup none"),
            }
            text
        }
        TerminatorKind::Assert {
            cond,
            expected,
            target,
            cleanup,
            msg,
        } => {
            let mut text = format!(
                "assert {} expected {} msg {}",
                operand_text(cond, ctx)?,
                if *expected { "true" } else { "false" },
                assert_msg_text(msg)
            );
            let _ = write!(text, " -> bb{}", target.to_raw());
            match cleanup {
                Some(bb) => {
                    let _ = write!(text, " cleanup bb{}", bb.to_raw());
                }
                None => text.push_str(" cleanup none"),
            }
            text
        }
        TerminatorKind::Drop {
            place,
            target,
            cleanup,
        } => {
            let mut text = format!("drop {}", place_text(place));
            let _ = write!(text, " -> bb{}", target.to_raw());
            match cleanup {
                Some(bb) => {
                    let _ = write!(text, " cleanup bb{}", bb.to_raw());
                }
                None => text.push_str(" cleanup none"),
            }
            text
        }
    })
}

fn assert_msg_text(msg: &AssertMessage) -> String {
    match msg {
        AssertMessage::Overflow(op) => format!("overflow_{}", bin_op_text(*op).to_lowercase()),
        AssertMessage::DivisionByZero => "division_by_zero".to_string(),
        AssertMessage::RemainderByZero => "remainder_by_zero".to_string(),
        AssertMessage::BoundsCheck => "bounds_check".to_string(),
    }
}

fn bin_op_text(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Rem => "rem",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::Lt => "lt",
        BinOp::Gt => "gt",
        BinOp::LtEq => "lte",
        BinOp::GtEq => "gte",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::BitAnd => "bitand",
        BinOp::BitOr => "bitor",
        BinOp::BitXor => "bitxor",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
    }
}

fn un_op_text(op: UnOp) -> &'static str {
    match op {
        UnOp::Not => "not",
        UnOp::Neg => "neg",
        UnOp::Deref => "deref",
    }
}

fn cast_kind_text(kind: CastKind) -> &'static str {
    match kind {
        CastKind::IntToInt => "int_to_int",
        CastKind::FloatToInt => "float_to_int",
        CastKind::IntToFloat => "int_to_float",
        CastKind::FloatToFloat => "float_to_float",
        CastKind::PtrToPtr => "ptr_to_ptr",
        CastKind::FnPtrToPtr => "fnptr_to_ptr",
        CastKind::PtrToInt => "ptr_to_int",
        CastKind::IntToPtr => "int_to_ptr",
    }
}

fn place_text(place: &Place) -> String {
    let mut text = format!("_{}", place.local.to_raw());
    for projection in &place.projection {
        match projection {
            ProjectionElem::Deref => text.push_str(".deref"),
            ProjectionElem::Field(f) => {
                let _ = write!(text, ".f{}", f.to_raw());
            }
            ProjectionElem::Downcast(v) => {
                let _ = write!(text, ".v{}", v.to_raw());
            }
            ProjectionElem::Index(local) => {
                let _ = write!(text, ".idx{}", local.to_raw());
            }
            ProjectionElem::ConstantIndex {
                offset,
                min_length,
                from_end,
            } => {
                let _ = write!(text, ".cidx{offset}:{min_length}:{}", u8_from(*from_end));
            }
            ProjectionElem::Subslice { from, to, from_end } => {
                let _ = write!(text, ".sub{from}:{to}:{}", u8_from(*from_end));
            }
        }
    }
    text
}

fn u8_from(flag: bool) -> u8 {
    u8::from(flag)
}

fn rvalue_text(rvalue: &Rvalue, ctx: &TyCtxMut) -> Result<String, TextError> {
    Ok(match rvalue {
        Rvalue::Use(operand) => format!("use {}", operand_text(operand, ctx)?),
        Rvalue::Ref(place, kind) => {
            let kind = match kind {
                BorrowKind::Shared => "shared",
                BorrowKind::Mut {
                    allow_two_phase_borrow: false,
                } => "mut",
                BorrowKind::Mut {
                    allow_two_phase_borrow: true,
                } => "mut_two_phase",
                BorrowKind::Unique => "unique",
            };
            format!("ref {kind} {}", place_text(place))
        }
        Rvalue::BinaryOp(op, ops) => format!(
            "binary {} {} {}",
            bin_op_text(*op),
            operand_text(&ops[0], ctx)?,
            operand_text(&ops[1], ctx)?
        ),
        Rvalue::UnaryOp(op, operand) => {
            format!("unary {} {}", un_op_text(*op), operand_text(operand, ctx)?)
        }
        Rvalue::Aggregate(kind, operands) => {
            let head = match kind {
                AggregateKind::Array(ty) => format!("aggregate array {}", ty_text(*ty, ctx)?),
                AggregateKind::Tuple => "aggregate tuple".to_string(),
                AggregateKind::Adt(adt, variant, substs) => format!(
                    "aggregate adt {} v{} {}",
                    adt.to_raw(),
                    variant.to_raw(),
                    substs_text(*substs, ctx)?
                ),
                AggregateKind::Closure(closure, substs) => format!(
                    "aggregate closure {} {}",
                    closure.to_raw(),
                    substs_text(*substs, ctx)?
                ),
            };
            let mut text = head;
            text.push_str(" [");
            for (i, operand) in operands.iter().enumerate() {
                if i > 0 {
                    text.push_str(" ,");
                }
                let _ = write!(text, " {}", operand_text(operand, ctx)?);
            }
            text.push_str(" ]");
            text
        }
        Rvalue::Discriminant(place) => format!("discriminant {}", place_text(place)),
        Rvalue::Len(place) => format!("len {}", place_text(place)),
        Rvalue::Cast(kind, operand, ty) => format!(
            "cast {} {} {}",
            cast_kind_text(*kind),
            operand_text(operand, ctx)?,
            ty_text(*ty, ctx)?
        ),
        Rvalue::Repeat(operand, constant) => format!(
            "repeat {} {}",
            operand_text(operand, ctx)?,
            const_text(constant, ctx)?
        ),
    })
}

fn operand_text(operand: &Operand, ctx: &TyCtxMut) -> Result<String, TextError> {
    Ok(match operand {
        Operand::Copy(place) => format!("copy {}", place_text(place)),
        Operand::Move(place) => format!("move {}", place_text(place)),
        Operand::Constant(constant) => format!("const {}", const_text(constant, ctx)?),
    })
}

fn const_text(constant: &MirConst, ctx: &TyCtxMut) -> Result<String, TextError> {
    let ty = ty_text(constant.ty, ctx)?;
    Ok(match &constant.kind {
        MirConstKind::Int(v) => format!("int {v} {ty}"),
        MirConstKind::Uint(v) => format!("uint {v} {ty}"),
        MirConstKind::FloatBits(bits) => format!("fbits {bits} {ty}"),
        MirConstKind::Bool(v) => format!("bool {v} {ty}"),
        MirConstKind::Char(v) => format!("char {v:?} {ty}"),
        MirConstKind::Unit => format!("unit {ty}"),
        MirConstKind::Fn(def, substs) => {
            format!("fn {} {} {ty}", def.to_raw(), substs_text(*substs, ctx)?)
        }
        MirConstKind::ConstRef(def, substs) => {
            format!(
                "const_ref {} {} {ty}",
                def.to_raw(),
                substs_text(*substs, ctx)?
            )
        }
        MirConstKind::StaticRef {
            def_id,
            init,
            is_mut,
        } => format!(
            "static_ref {} {} {} {} {ty}",
            def_id.to_raw(),
            if *is_mut { "mut" } else { "not" },
            const_text(init, ctx)?,
            "",
        ),
        MirConstKind::Aggregate(fields) => {
            let mut text = String::from("aggregate [");
            for (i, field) in fields.iter().enumerate() {
                if i > 0 {
                    text.push_str(" ,");
                }
                let _ = write!(text, " {}", const_text(field, ctx)?);
            }
            let _ = write!(text, " ] {ty}");
            text
        }
        MirConstKind::Variant {
            adt_id,
            variant_idx,
            fields,
        } => {
            let mut text = format!("variant {} v{} [", adt_id.to_raw(), variant_idx.to_raw());
            for (i, field) in fields.iter().enumerate() {
                if i > 0 {
                    text.push_str(" ,");
                }
                let _ = write!(text, " {}", const_text(field, ctx)?);
            }
            let _ = write!(text, " ] {ty}");
            text
        }
        MirConstKind::SizeOf(ty_inner) => format!("size_of {} {ty}", ty_text(*ty_inner, ctx)?),
        MirConstKind::Error => format!("error {ty}"),
        MirConstKind::String(_) => {
            return Err(TextError::Unsupported(
                "MirConstKind::String (interner-bound Name)".to_string(),
            ));
        }
        MirConstKind::VirtualMethod { .. } => {
            return Err(TextError::Unsupported(
                "MirConstKind::VirtualMethod (interner-bound Name)".to_string(),
            ));
        }
    })
}

fn region_text(region: Region) -> Result<String, TextError> {
    Ok(match region {
        Region::Erased => "'_".to_string(),
        Region::Static => "'static".to_string(),
        Region::Var(vid) => format!("'#{})", vid.to_raw()),
        other => {
            return Err(TextError::Unsupported(format!(
                "region {other:?} — v1 supports erased/static/var"
            )));
        }
    })
}

fn substs_text(substs: glyim_type::Substitution, ctx: &TyCtxMut) -> Result<String, TextError> {
    let args = ctx.substitution_args(substs);
    let mut text = String::from("[");
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            text.push(',');
        }
        let _ = write!(text, " {}", generic_arg_text(arg, ctx)?);
    }
    text.push_str(" ]");
    Ok(text)
}

fn generic_arg_text(arg: &GenericArg, ctx: &TyCtxMut) -> Result<String, TextError> {
    Ok(match arg {
        GenericArg::Ty(ty) => ty_text(*ty, ctx)?,
        GenericArg::Lifetime(region) => {
            let text = region_text(region.clone())?;
            format!("lifetime {text}")
        }
        GenericArg::Const(constant) => format!("ty_const {}", type_const_text(constant, ctx)?),
    })
}

/// A type-level `Const` (e.g. array counts): `uint 4 usize`.
fn type_const_text(constant: &Const, ctx: &TyCtxMut) -> Result<String, TextError> {
    let ty = ty_text(constant.ty, ctx)?;
    Ok(match &constant.kind {
        ConstKind::Uint(v) => format!("uint {v} {ty}"),
        ConstKind::Int(v) => format!("int {v} {ty}"),
        ConstKind::Bool(v) => format!("bool {v} {ty}"),
        ConstKind::Unit => format!("unit {ty}"),
        other => {
            return Err(TextError::Unsupported(format!(
                "ConstKind::{other:?} — v1 supports int/uint/bool/unit"
            )));
        }
    })
}

/// Type spelling (prefix grammar, whitespace-tokenized, no sigils).
fn ty_text(ty: Ty, ctx: &TyCtxMut) -> Result<String, TextError> {
    match ctx.ty_kind(ty) {
        TyKind::Never => Ok("never".to_string()),
        TyKind::Unit => Ok("unit".to_string()),
        TyKind::Bool => Ok("bool".to_string()),
        TyKind::Char => Ok("char".to_string()),
        TyKind::String => Ok("str".to_string()),
        TyKind::Unknown => Ok("unknown".to_string()),
        TyKind::Int(t) => Ok(match t {
            IntTy::I8 => "i8".to_string(),
            IntTy::I16 => "i16".to_string(),
            IntTy::I32 => "i32".to_string(),
            IntTy::I64 => "i64".to_string(),
            IntTy::Isize => "isize".to_string(),
        }),
        TyKind::Uint(t) => Ok(match t {
            UintTy::U8 => "u8".to_string(),
            UintTy::U16 => "u16".to_string(),
            UintTy::U32 => "u32".to_string(),
            UintTy::U64 => "u64".to_string(),
            UintTy::Usize => "usize".to_string(),
        }),
        TyKind::Float(t) => Ok(match t {
            FloatTy::F32 => "f32".to_string(),
            FloatTy::F64 => "f64".to_string(),
        }),
        TyKind::Infer(var) => Ok(match var {
            glyim_type::InferVar::Ty(v) => format!("infer_t#{}", v.to_raw()),
            glyim_type::InferVar::Int(v) => format!("infer_i#{}", v.to_raw()),
            glyim_type::InferVar::Float(v) => format!("infer_f#{}", v.to_raw()),
        }),
        TyKind::Ref(region, inner, mutability) => Ok(format!(
            "ref {} {} {}",
            region_text(region.clone())?,
            match mutability {
                Mutability::Mut => "mut",
                Mutability::Not => "not",
            },
            ty_text(*inner, ctx)?
        )),
        TyKind::RawPtr(inner, mutability) => Ok(format!(
            "raw {} {}",
            match mutability {
                Mutability::Mut => "mut",
                Mutability::Not => "not",
            },
            ty_text(*inner, ctx)?
        )),
        TyKind::Slice(inner) => Ok(format!("slice {}", ty_text(*inner, ctx)?)),
        TyKind::Array(inner, count) => Ok(format!(
            "array {} {}",
            ty_text(*inner, ctx)?,
            type_const_text(count, ctx)?
        )),
        TyKind::Tuple(substs) => Ok(format!("tuple {}", substs_text(*substs, ctx)?)),
        TyKind::Adt(id, substs) => Ok(format!(
            "adt {} {}",
            id.to_raw(),
            substs_text(*substs, ctx)?
        )),
        TyKind::FnDef(id, substs) => Ok(format!(
            "fndef {} {}",
            id.to_raw(),
            substs_text(*substs, ctx)?
        )),
        TyKind::Closure(id, substs) => Ok(format!(
            "closure {} {}",
            id.to_raw(),
            substs_text(*substs, ctx)?
        )),
        other => Err(TextError::Unsupported(format!(
            "TyKind::{other:?} — v1 supports primitives/composites/ids/infer/unknown"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse `.gmir` text back into a [`Body`], minting types into `ctx`.
pub fn parse_body(src: &str, ctx: &mut TyCtxMut) -> Result<Body, TextError> {
    Parser::new(src, ctx).parse()
}

struct Parser<'a> {
    lines: Vec<&'a str>,
    line: usize,
    ctx: &'a mut TyCtxMut,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, ctx: &'a mut TyCtxMut) -> Self {
        Self {
            lines: src.lines().collect(),
            line: 0,
            ctx,
        }
    }

    fn parse(&mut self) -> Result<Body, TextError> {
        let header = self.expect_line_starting_with("fn ")?;
        let rest = header
            .strip_prefix("fn ")
            .and_then(|r| r.strip_suffix(" {"))
            .ok_or_else(|| self.err("expected `fn <def> -> <ty> {`"))?;
        let (owner_text, ret_text) = rest
            .split_once(" -> ")
            .ok_or_else(|| self.err("expected `fn <def> -> <ty> {`"))?;
        let owner =
            parse_def_id(owner_text.trim()).ok_or_else(|| self.err("expected owner `k.v`"))?;
        let return_ty = self.parse_ty_tokens(ret_text.split_whitespace().collect())?;

        let mut body = Body::dummy(owner);
        body.return_ty = return_ty;
        // `Body::dummy` seeds one block/local; the text defines both whole.
        body.locals = IndexVec::new();
        body.basic_blocks = IndexVec::new();

        // Header body: `args N`, `local ...` lines, then `bbK {` blocks.
        loop {
            let line = self
                .next_line()?
                .ok_or_else(|| self.err("unexpected end of body"))?;
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("args ") {
                body.arg_count = rest
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| self.err("bad args count"))?;
            } else if let Some(rest) = line.strip_prefix("local _") {
                let mut tokens = rest.split_whitespace();
                let raw = tokens
                    .next()
                    .ok_or_else(|| self.err("local missing index"))?;
                let idx = raw
                    .parse::<u32>()
                    .map_err(|_| self.err("bad local index"))?;
                let mutability = match tokens.next() {
                    Some("mut") => Mutability::Mut,
                    Some("not") => Mutability::Not,
                    _ => return Err(self.err("local mutability must be `mut` or `not`")),
                };
                let ty = self.parse_ty_tokens(tokens.collect::<Vec<_>>())?;
                let expected = idx as usize;
                while body.locals.len() < expected {
                    body.locals.push(LocalDecl {
                        ty: return_ty,
                        mutability: Mutability::Not,
                        source_info: SourceInfo::new(Span::DUMMY),
                    });
                }
                let _ = body.locals.push(LocalDecl {
                    ty,
                    mutability,
                    source_info: SourceInfo::new(Span::DUMMY),
                });
            } else if line.starts_with("bb") {
                let block = self.parse_block(line)?;
                body.basic_blocks.push(block);
            } else if line == "}" {
                return Ok(body);
            } else {
                return Err(self.err("expected `args`, `local`, `bb` or `}`"));
            }
        }
    }

    fn parse_block(&mut self, header: &str) -> Result<BasicBlockData, TextError> {
        if !header.ends_with(" {") {
            return Err(self.err("expected `bb<K> {`"));
        }
        let mut block = BasicBlockData::new(Terminator {
            kind: TerminatorKind::Unreachable,
            source_info: SourceInfo::new(Span::DUMMY),
        });
        loop {
            let line = self
                .next_line()?
                .ok_or_else(|| self.err("unexpected end of block"))?;
            let line = line.trim();
            if line == "}" {
                return Ok(block);
            }
            if line.starts_with("local ") || line.starts_with("args ") {
                return Err(self.err("`local`/`args` belong to the fn header"));
            }
            if let Some(rest) = line.strip_prefix("storage_live ") {
                let local = rest
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| self.err("bad local"))?;
                block.statements.push(Statement {
                    kind: StatementKind::StorageLive(LocalIdx::from_usize(local as usize)),
                    source_info: SourceInfo::new(Span::DUMMY),
                });
            } else if let Some(rest) = line.strip_prefix("storage_dead ") {
                let local = rest
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| self.err("bad local"))?;
                block.statements.push(Statement {
                    kind: StatementKind::StorageDead(LocalIdx::from_usize(local as usize)),
                    source_info: SourceInfo::new(Span::DUMMY),
                });
            } else if line == "nop" {
                block.statements.push(Statement {
                    kind: StatementKind::Nop,
                    source_info: SourceInfo::new(Span::DUMMY),
                });
            } else if let Some((dest_text, rvalue_text)) = line.split_once(" := ") {
                let dest = parse_place(dest_text.trim())
                    .ok_or_else(|| self.err("bad assign destination"))?;
                let mut tokens: Vec<&str> = rvalue_text.split_whitespace().collect();
                let rvalue = self.parse_rvalue(&mut tokens)?;
                block.statements.push(Statement {
                    kind: StatementKind::Assign(dest, rvalue),
                    source_info: SourceInfo::new(Span::DUMMY),
                });
            } else {
                let mut tokens: Vec<&str> = line.split_whitespace().collect();
                let terminator = self.parse_terminator(&mut tokens)?;
                block.terminator = Terminator {
                    kind: terminator,
                    source_info: SourceInfo::new(Span::DUMMY),
                };
            }
        }
    }

    // -- token parsers (each consumes from a front cursor) ------------------

    fn parse_rvalue(&mut self, tokens: &mut Vec<&'a str>) -> Result<Rvalue, TextError> {
        let head = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("empty rvalue"))?;
        *tokens = tokens[1..].to_vec();
        match head {
            "use" => Ok(Rvalue::Use(self.parse_operand(tokens)?)),
            "ref" => {
                let kind = match tokens.first() {
                    Some(&"shared") => BorrowKind::Shared,
                    Some(&"mut") => BorrowKind::Mut {
                        allow_two_phase_borrow: false,
                    },
                    Some(&"mut_two_phase") => BorrowKind::Mut {
                        allow_two_phase_borrow: true,
                    },
                    Some(&"unique") => BorrowKind::Unique,
                    _ => return Err(self.err("bad borrow kind")),
                };
                *tokens = tokens[1..].to_vec();
                let place = self.parse_place_tokens(tokens)?;
                Ok(Rvalue::Ref(place, kind))
            }
            "binary" => {
                let op = parse_bin_op(
                    tokens
                        .first()
                        .copied()
                        .ok_or_else(|| self.err("missing binop"))?,
                )
                .ok_or_else(|| self.err("bad binop"))?;
                *tokens = tokens[1..].to_vec();
                let lhs = self.parse_operand(tokens)?;
                let rhs = self.parse_operand(tokens)?;
                Ok(Rvalue::binary_op(op, lhs, rhs))
            }
            "unary" => {
                let op = match tokens.first() {
                    Some(&"not") => UnOp::Not,
                    Some(&"neg") => UnOp::Neg,
                    Some(&"deref") => UnOp::Deref,
                    _ => return Err(self.err("bad unop")),
                };
                *tokens = tokens[1..].to_vec();
                Ok(Rvalue::UnaryOp(op, self.parse_operand(tokens)?))
            }
            "aggregate" => self.parse_aggregate(tokens),
            "discriminant" => Ok(Rvalue::Discriminant(self.parse_place_tokens(tokens)?)),
            "len" => Ok(Rvalue::Len(self.parse_place_tokens(tokens)?)),
            "cast" => {
                let kind = match tokens.first().copied() {
                    Some("int_to_int") => CastKind::IntToInt,
                    Some("float_to_int") => CastKind::FloatToInt,
                    Some("int_to_float") => CastKind::IntToFloat,
                    Some("float_to_float") => CastKind::FloatToFloat,
                    Some("ptr_to_ptr") => CastKind::PtrToPtr,
                    Some("fnptr_to_ptr") => CastKind::FnPtrToPtr,
                    Some("ptr_to_int") => CastKind::PtrToInt,
                    Some("int_to_ptr") => CastKind::IntToPtr,
                    _ => return Err(self.err("bad cast kind")),
                };
                *tokens = tokens[1..].to_vec();
                let operand = self.parse_operand(tokens)?;
                let ty = self.parse_ty_from(tokens)?;
                Ok(Rvalue::Cast(kind, operand, ty))
            }
            "repeat" => {
                let operand = self.parse_operand(tokens)?;
                let constant = self.parse_mir_const(tokens)?;
                Ok(Rvalue::Repeat(operand, constant))
            }
            other => Err(self.err(&format!("unknown rvalue `{other}`"))),
        }
    }

    fn parse_aggregate(&mut self, tokens: &mut Vec<&'a str>) -> Result<Rvalue, TextError> {
        let kind = match tokens.first() {
            Some(&"array") => {
                *tokens = tokens[1..].to_vec();
                AggregateKind::Array(self.parse_ty_from(tokens)?)
            }
            Some(&"tuple") => {
                *tokens = tokens[1..].to_vec();
                AggregateKind::Tuple
            }
            Some(&"adt") => {
                *tokens = tokens[1..].to_vec();
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad adt id"))?;
                *tokens = tokens[1..].to_vec();
                let variant = parse_v_suffix(tokens.first().copied().unwrap_or(""))
                    .ok_or_else(|| self.err("expected `vN` variant"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                AggregateKind::Adt(AdtId::from_usize(id as usize), variant, substs)
            }
            Some(&"closure") => {
                *tokens = tokens[1..].to_vec();
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad closure id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                AggregateKind::Closure(ClosureId::from_usize(id as usize), substs)
            }
            _ => return Err(self.err("expected array/tuple/adt/closure aggregate")),
        };
        let operands = self.parse_operand_list(tokens)?;
        Ok(Rvalue::Aggregate(kind, operands))
    }

    fn parse_operand(&mut self, tokens: &mut Vec<&'a str>) -> Result<Operand, TextError> {
        let head = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("empty operand"))?;
        *tokens = tokens[1..].to_vec();
        match head {
            "copy" => Ok(Operand::Copy(self.parse_place_tokens(tokens)?)),
            "move" => Ok(Operand::Move(self.parse_place_tokens(tokens)?)),
            "const" => Ok(Operand::Constant(self.parse_mir_const(tokens)?)),
            other => Err(self.err(&format!("unknown operand `{other}`"))),
        }
    }

    fn parse_operand_list(&mut self, tokens: &mut Vec<&'a str>) -> Result<Vec<Operand>, TextError> {
        if tokens.first() != Some(&"[") {
            return Err(self.err("expected `[` operand list"));
        }
        *tokens = tokens[1..].to_vec();
        let mut operands = Vec::new();
        loop {
            match tokens.first() {
                Some(&"]") => {
                    *tokens = tokens[1..].to_vec();
                    return Ok(operands);
                }
                Some(&",") => {
                    *tokens = tokens[1..].to_vec();
                }
                Some(_) => operands.push(self.parse_operand(tokens)?),
                None => return Err(self.err("unterminated operand list")),
            }
        }
    }

    fn parse_mir_const(&mut self, tokens: &mut Vec<&'a str>) -> Result<MirConst, TextError> {
        let tag = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("empty const"))?;
        *tokens = tokens[1..].to_vec();
        let parse_ty = |p: &mut Self, tokens: &mut Vec<&'a str>| p.parse_ty_from(tokens);
        match tag {
            "int" => {
                let v: i128 = tokens
                    .first()
                    .and_then(|t| t.parse().ok())
                    .ok_or_else(|| self.err("bad int value"))?;
                *tokens = tokens[1..].to_vec();
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Int(v),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "uint" => {
                let v: u128 = tokens
                    .first()
                    .and_then(|t| t.parse().ok())
                    .ok_or_else(|| self.err("bad uint value"))?;
                *tokens = tokens[1..].to_vec();
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Uint(v),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "fbits" => {
                let bits: u64 = tokens
                    .first()
                    .and_then(|t| t.parse().ok())
                    .ok_or_else(|| self.err("bad float bits"))?;
                *tokens = tokens[1..].to_vec();
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::FloatBits(bits),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "bool" => {
                let v = matches!(tokens.first(), Some(&"true"));
                if !matches!(tokens.first(), Some(&"true" | &"false")) {
                    return Err(self.err("bad bool value"));
                }
                *tokens = tokens[1..].to_vec();
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Bool(v),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "char" => {
                let spelled = tokens
                    .first()
                    .copied()
                    .ok_or_else(|| self.err("bad char"))?;
                let v = parse_char(spelled).ok_or_else(|| self.err("bad char literal"))?;
                *tokens = tokens[1..].to_vec();
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Char(v),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "unit" => {
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Unit,
                    ty,
                    span: Span::DUMMY,
                })
            }
            "fn" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad fn id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Fn(FnDefId::from_usize(id as usize), substs),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "const_ref" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad const id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::ConstRef(ConstDefId::from_usize(id as usize), substs),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "static_ref" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad static id"))?;
                *tokens = tokens[1..].to_vec();
                let is_mut = match tokens.first() {
                    Some(&"mut") => true,
                    Some(&"not") => false,
                    _ => return Err(self.err("bad static mutability")),
                };
                *tokens = tokens[1..].to_vec();
                let init = Box::new(self.parse_mir_const(tokens)?);
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::StaticRef {
                        def_id: StaticDefId::from_usize(id as usize),
                        init,
                        is_mut,
                    },
                    ty,
                    span: Span::DUMMY,
                })
            }
            "aggregate" => {
                let fields = self.parse_mir_const_list(tokens)?;
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Aggregate(fields),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "variant" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad variant adt id"))?;
                *tokens = tokens[1..].to_vec();
                let variant = parse_v_suffix(tokens.first().copied().unwrap_or(""))
                    .ok_or_else(|| self.err("expected `vN` variant"))?;
                *tokens = tokens[1..].to_vec();
                let fields = self.parse_mir_const_list(tokens)?;
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Variant {
                        adt_id: AdtId::from_usize(id as usize),
                        variant_idx: variant,
                        fields,
                    },
                    ty,
                    span: Span::DUMMY,
                })
            }
            "size_of" => {
                let inner = self.parse_ty_from(tokens)?;
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::SizeOf(inner),
                    ty,
                    span: Span::DUMMY,
                })
            }
            "error" => {
                let ty = parse_ty(self, tokens)?;
                Ok(MirConst {
                    kind: MirConstKind::Error,
                    ty,
                    span: Span::DUMMY,
                })
            }
            other => Err(self.err(&format!("unknown const `{other}`"))),
        }
    }

    fn parse_mir_const_list(
        &mut self,
        tokens: &mut Vec<&'a str>,
    ) -> Result<Vec<MirConst>, TextError> {
        if tokens.first() != Some(&"[") {
            return Err(self.err("expected `[` const list"));
        }
        *tokens = tokens[1..].to_vec();
        let mut fields = Vec::new();
        loop {
            match tokens.first() {
                Some(&"]") => {
                    *tokens = tokens[1..].to_vec();
                    return Ok(fields);
                }
                Some(&",") => {
                    *tokens = tokens[1..].to_vec();
                }
                Some(_) => fields.push(self.parse_mir_const(tokens)?),
                None => return Err(self.err("unterminated const list")),
            }
        }
    }

    fn parse_terminator(&mut self, tokens: &mut Vec<&'a str>) -> Result<TerminatorKind, TextError> {
        let head = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("empty terminator"))?;
        *tokens = tokens[1..].to_vec();
        match head {
            "ret" => Ok(TerminatorKind::Return),
            "unreachable" => Ok(TerminatorKind::Unreachable),
            "goto" => {
                let bb = parse_bb(tokens.first().copied().unwrap_or(""))
                    .ok_or_else(|| self.err("bad goto target"))?;
                *tokens = tokens[1..].to_vec();
                Ok(TerminatorKind::Goto { target: bb })
            }
            "switch" => {
                let discr = self.parse_operand(tokens)?;
                let switch_ty = self.parse_ty_from(tokens)?;
                if tokens.first() != Some(&"[") {
                    return Err(self.err("expected `[` switch targets"));
                }
                *tokens = tokens[1..].to_vec();
                let mut branches: Vec<(u128, BasicBlockIdx)> = Vec::new();
                let mut otherwise = None;
                let mut expecting_value = true;
                let mut value = 0u128;
                loop {
                    match tokens.first() {
                        Some(&"]") => {
                            // Rendered form: `[ v bbN ... ] else bbM`.
                            *tokens = tokens[1..].to_vec();
                            if tokens.first() == Some(&"else") {
                                *tokens = tokens[1..].to_vec();
                                otherwise = Some(
                                    parse_bb(tokens.first().copied().unwrap_or(""))
                                        .ok_or_else(|| self.err("bad switch otherwise"))?,
                                );
                                *tokens = tokens[1..].to_vec();
                            }
                            break;
                        }
                        Some(&",") => {
                            *tokens = tokens[1..].to_vec();
                        }
                        Some(tok) => {
                            if expecting_value {
                                value = tok
                                    .parse::<u128>()
                                    .map_err(|_| self.err("bad switch value"))?;
                            } else {
                                let bb =
                                    parse_bb(tok).ok_or_else(|| self.err("bad switch target"))?;
                                branches.push((value, bb));
                            }
                            expecting_value = !expecting_value;
                            *tokens = tokens[1..].to_vec();
                        }
                        None => return Err(self.err("unterminated switch targets")),
                    }
                }
                Ok(TerminatorKind::SwitchInt {
                    discr,
                    switch_ty,
                    targets: SwitchTargets::new(
                        branches.into_boxed_slice(),
                        otherwise.ok_or_else(|| self.err("switch missing `else`"))?,
                    ),
                })
            }
            "call" => {
                let func = self.parse_operand(tokens)?;
                if tokens.first() != Some(&"(") {
                    return Err(self.err("expected `(` call args"));
                }
                *tokens = tokens[1..].to_vec();
                let mut args = Vec::new();
                loop {
                    match tokens.first() {
                        Some(&")") => {
                            *tokens = tokens[1..].to_vec();
                            break;
                        }
                        Some(&",") => {
                            *tokens = tokens[1..].to_vec();
                        }
                        Some(_) => args.push(self.parse_operand(tokens)?),
                        None => return Err(self.err("unterminated call args")),
                    }
                }
                if tokens.first() != Some(&"->") {
                    return Err(self.err("expected `-> <dest>`"));
                }
                *tokens = tokens[1..].to_vec();
                let destination = self.parse_place_tokens(tokens)?;
                let target = self.parse_continue(tokens)?;
                let cleanup = self.parse_cleanup(tokens)?;
                Ok(TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target,
                    cleanup,
                })
            }
            "assert" => {
                let cond = self.parse_operand(tokens)?;
                let expected = match tokens.first() {
                    Some(&"expected") => match tokens.get(1) {
                        Some(&"true") => true,
                        Some(&"false") => false,
                        _ => return Err(self.err("assert needs `expected true|false`")),
                    },
                    _ => return Err(self.err("assert needs `expected`")),
                };
                *tokens = tokens[2..].to_vec();
                if tokens.first() != Some(&"msg") {
                    return Err(self.err("assert needs `msg`"));
                }
                *tokens = tokens[1..].to_vec();
                let msg = self.parse_assert_msg(tokens)?;
                let target = self.parse_arrow_bb(tokens)?;
                let cleanup = self.parse_cleanup(tokens)?;
                Ok(TerminatorKind::Assert {
                    cond,
                    expected,
                    target,
                    cleanup,
                    msg,
                })
            }
            "drop" => {
                let place = self.parse_place_tokens(tokens)?;
                let target = self.parse_arrow_bb(tokens)?;
                let cleanup = self.parse_cleanup(tokens)?;
                Ok(TerminatorKind::Drop {
                    place,
                    target,
                    cleanup,
                })
            }
            other => Err(self.err(&format!("unknown terminator `{other}`"))),
        }
    }

    fn parse_assert_msg(&mut self, tokens: &mut Vec<&'a str>) -> Result<AssertMessage, TextError> {
        let spelled = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing assert msg"))?;
        *tokens = tokens[1..].to_vec();
        Ok(match spelled {
            "division_by_zero" => AssertMessage::DivisionByZero,
            "remainder_by_zero" => AssertMessage::RemainderByZero,
            "bounds_check" => AssertMessage::BoundsCheck,
            overflow if overflow.starts_with("overflow_") => AssertMessage::Overflow(
                parse_bin_op(overflow.strip_prefix("overflow_").unwrap_or(""))
                    .ok_or_else(|| self.err("bad overflow op"))?,
            ),
            other => return Err(self.err(&format!("unknown assert msg `{other}`"))),
        })
    }

    fn parse_arrow_bb(&mut self, tokens: &mut Vec<&'a str>) -> Result<BasicBlockIdx, TextError> {
        if tokens.first() != Some(&"->") {
            return Err(self.err("expected `-> bb<N>`"));
        }
        *tokens = tokens[1..].to_vec();
        let bb = parse_bb(tokens.first().copied().unwrap_or(""))
            .ok_or_else(|| self.err("bad target block"))?;
        *tokens = tokens[1..].to_vec();
        Ok(bb)
    }

    fn parse_continue(
        &mut self,
        tokens: &mut Vec<&'a str>,
    ) -> Result<Option<BasicBlockIdx>, TextError> {
        if tokens.first() != Some(&"continue") {
            return Err(self.err("expected `continue bb<N>|none`"));
        }
        *tokens = tokens[1..].to_vec();
        match tokens.first() {
            Some(&"none") => {
                *tokens = tokens[1..].to_vec();
                Ok(None)
            }
            Some(bb) => {
                let parsed = parse_bb(bb).ok_or_else(|| self.err("bad continue block"))?;
                *tokens = tokens[1..].to_vec();
                Ok(Some(parsed))
            }
            None => Err(self.err("missing continue target")),
        }
    }

    fn parse_cleanup(
        &mut self,
        tokens: &mut Vec<&'a str>,
    ) -> Result<Option<BasicBlockIdx>, TextError> {
        if tokens.first() != Some(&"cleanup") {
            return Err(self.err("expected `cleanup bb<N>|none`"));
        }
        *tokens = tokens[1..].to_vec();
        match tokens.first() {
            Some(&"none") => {
                *tokens = tokens[1..].to_vec();
                Ok(None)
            }
            Some(bb) => {
                let parsed = parse_bb(bb).ok_or_else(|| self.err("bad cleanup block"))?;
                *tokens = tokens[1..].to_vec();
                Ok(Some(parsed))
            }
            None => Err(self.err("missing cleanup target")),
        }
    }

    fn parse_place_tokens(&mut self, tokens: &mut Vec<&'a str>) -> Result<Place, TextError> {
        let spelled = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing place"))?;
        *tokens = tokens[1..].to_vec();
        parse_place(spelled).ok_or_else(|| self.err("bad place"))
    }

    /// Parse a type from the remaining tokens (prefix grammar).
    fn parse_ty_from(&mut self, tokens: &mut Vec<&'a str>) -> Result<Ty, TextError> {
        let head = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing type"))?;
        *tokens = tokens[1..].to_vec();
        self.parse_ty_tokens(vec![head])
    }

    /// Parse a type from a dedicated token list (whole-remaining).
    fn parse_ty_tokens(&mut self, tokens: Vec<&'a str>) -> Result<Ty, TextError> {
        let mut cursor = tokens;
        let ty = self.parse_ty_inner(&mut cursor)?;
        if !cursor.is_empty() {
            return Err(self.err("trailing tokens after type"));
        }
        Ok(ty)
    }

    fn parse_ty_inner(&mut self, tokens: &mut Vec<&'a str>) -> Result<Ty, TextError> {
        let head = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing type"))?;
        *tokens = tokens[1..].to_vec();
        let simple = |name: &str| -> Option<TyKind> {
            Some(match name {
                "never" => TyKind::Never,
                "unit" => TyKind::Unit,
                "bool" => TyKind::Bool,
                "char" => TyKind::Char,
                "str" => TyKind::String,
                "unknown" => TyKind::Unknown,
                "i8" => TyKind::Int(IntTy::I8),
                "i16" => TyKind::Int(IntTy::I16),
                "i32" => TyKind::Int(IntTy::I32),
                "i64" => TyKind::Int(IntTy::I64),
                "isize" => TyKind::Int(IntTy::Isize),
                "u8" => TyKind::Uint(UintTy::U8),
                "u16" => TyKind::Uint(UintTy::U16),
                "u32" => TyKind::Uint(UintTy::U32),
                "u64" => TyKind::Uint(UintTy::U64),
                "usize" => TyKind::Uint(UintTy::Usize),
                "f32" => TyKind::Float(FloatTy::F32),
                "f64" => TyKind::Float(FloatTy::F64),
                _ => return None,
            })
        };
        if let Some(kind) = simple(head) {
            return Ok(self.ctx.mk_ty(kind));
        }
        match head {
            "ref" => {
                let region = self.parse_region(tokens)?;
                let mutability = match tokens.first() {
                    Some(&"mut") => Mutability::Mut,
                    Some(&"not") => Mutability::Not,
                    _ => return Err(self.err("ref needs `mut|not`")),
                };
                *tokens = tokens[1..].to_vec();
                let inner = self.parse_ty_inner(tokens)?;
                Ok(self.ctx.mk_ty(TyKind::Ref(region, inner, mutability)))
            }
            "raw" => {
                let mutability = match tokens.first() {
                    Some(&"mut") => Mutability::Mut,
                    Some(&"not") => Mutability::Not,
                    _ => return Err(self.err("raw needs `mut|not`")),
                };
                *tokens = tokens[1..].to_vec();
                let inner = self.parse_ty_inner(tokens)?;
                Ok(self.ctx.mk_ty(TyKind::RawPtr(inner, mutability)))
            }
            "slice" => {
                let inner = self.parse_ty_inner(tokens)?;
                Ok(self.ctx.mk_ty(TyKind::Slice(inner)))
            }
            "array" => {
                let inner = self.parse_ty_inner(tokens)?;
                let count = self.parse_type_const(tokens)?;
                Ok(self.ctx.mk_ty(TyKind::Array(inner, count)))
            }
            "tuple" => {
                let substs = self.parse_substs(tokens)?;
                Ok(self.ctx.mk_ty(TyKind::Tuple(substs)))
            }
            "adt" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad adt id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                Ok(self.ctx.mk_adt(AdtId::from_usize(id as usize), substs))
            }
            "fndef" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad fndef id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                Ok(self
                    .ctx
                    .mk_ty(TyKind::FnDef(FnDefId::from_usize(id as usize), substs)))
            }
            "closure" => {
                let id = tokens
                    .first()
                    .and_then(|t| t.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad closure id"))?;
                *tokens = tokens[1..].to_vec();
                let substs = self.parse_substs(tokens)?;
                Ok(self
                    .ctx
                    .mk_ty(TyKind::Closure(ClosureId::from_usize(id as usize), substs)))
            }
            infer if infer.starts_with("infer_t#") => {
                let raw = infer
                    .strip_prefix("infer_t#")
                    .and_then(|r| r.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad infer var"))?;
                Ok(self.ctx.mk_ty(TyKind::Infer(glyim_type::InferVar::Ty(
                    glyim_type::TyVar::from_usize(raw as usize),
                ))))
            }
            infer if infer.starts_with("infer_i#") => {
                let raw = infer
                    .strip_prefix("infer_i#")
                    .and_then(|r| r.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad infer var"))?;
                Ok(self.ctx.mk_ty(TyKind::Infer(glyim_type::InferVar::Int(
                    glyim_type::IntVar::from_usize(raw as usize),
                ))))
            }
            infer if infer.starts_with("infer_f#") => {
                let raw = infer
                    .strip_prefix("infer_f#")
                    .and_then(|r| r.parse::<u32>().ok())
                    .ok_or_else(|| self.err("bad infer var"))?;
                Ok(self.ctx.mk_ty(TyKind::Infer(glyim_type::InferVar::Float(
                    glyim_type::FloatVar::from_usize(raw as usize),
                ))))
            }
            other => Err(self.err(&format!("unknown type `{other}`"))),
        }
    }

    fn parse_region(&mut self, tokens: &mut Vec<&'a str>) -> Result<Region, TextError> {
        let spelled = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing region"))?;
        *tokens = tokens[1..].to_vec();
        Ok(match spelled {
            "'_" => Region::Erased,
            "'static" => Region::Static,
            var if var.starts_with("'#") => Region::Var(glyim_type::RegionVid::from_usize(
                var.strip_prefix("'#")
                    .and_then(|r| r.parse::<usize>().ok())
                    .ok_or_else(|| self.err("bad region vid"))?,
            )),
            other => return Err(self.err(&format!("unknown region `{other}`"))),
        })
    }

    fn parse_type_const(&mut self, tokens: &mut Vec<&'a str>) -> Result<Const, TextError> {
        let tag = tokens
            .first()
            .copied()
            .ok_or_else(|| self.err("missing const"))?;
        *tokens = tokens[1..].to_vec();
        let kind = match tag {
            "uint" => ConstKind::Uint(
                tokens
                    .first()
                    .and_then(|t| t.parse::<u128>().ok())
                    .ok_or_else(|| self.err("bad uint const"))?,
            ),
            "int" => ConstKind::Int(
                tokens
                    .first()
                    .and_then(|t| t.parse::<i128>().ok())
                    .ok_or_else(|| self.err("bad int const"))?,
            ),
            "bool" => ConstKind::Bool(matches!(tokens.first(), Some(&"true"))),
            "unit" => ConstKind::Unit,
            other => return Err(self.err(&format!("unknown type const `{other}`"))),
        };
        if tag != "unit" {
            *tokens = tokens[1..].to_vec();
        }
        let ty = self.parse_ty_inner(tokens)?;
        Ok(Const { kind, ty })
    }

    fn parse_substs(
        &mut self,
        tokens: &mut Vec<&'a str>,
    ) -> Result<glyim_type::Substitution, TextError> {
        if tokens.first() != Some(&"[") {
            return Err(self.err("expected `[` substitution list"));
        }
        *tokens = tokens[1..].to_vec();
        let mut args: Vec<GenericArg> = Vec::new();
        loop {
            match tokens.first() {
                Some(&"]") => {
                    *tokens = tokens[1..].to_vec();
                    return Ok(self.ctx.intern_substitution(args));
                }
                Some(&",") => {
                    *tokens = tokens[1..].to_vec();
                }
                Some(&"lifetime") => {
                    *tokens = tokens[1..].to_vec();
                    args.push(GenericArg::Lifetime(self.parse_region(tokens)?));
                }
                Some(&"ty_const") => {
                    *tokens = tokens[1..].to_vec();
                    args.push(GenericArg::Const(self.parse_type_const(tokens)?));
                }
                Some(_) => args.push(GenericArg::Ty(self.parse_ty_inner(tokens)?)),
                None => return Err(self.err("unterminated substitution list")),
            }
        }
    }

    // -- line plumbing -------------------------------------------------------

    fn expect_line_starting_with(&mut self, prefix: &str) -> Result<&'a str, TextError> {
        for (i, line) in self.lines.iter().enumerate() {
            if line.trim_start().starts_with(prefix) {
                self.line = i + 1;
                return Ok(line.trim_start());
            }
        }
        Err(TextError::Parse(format!(
            "missing line starting with `{prefix}`"
        )))
    }

    fn next_line(&mut self) -> Result<Option<&'a str>, TextError> {
        while self.line < self.lines.len() {
            let line = self.lines[self.line];
            self.line += 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("//") {
                continue;
            }
            return Ok(Some(trimmed));
        }
        Ok(None)
    }

    fn err(&self, msg: &str) -> TextError {
        TextError::Parse(format!("line {}: {msg}", self.line + 1))
    }
}

fn parse_bin_op(spelled: &str) -> Option<BinOp> {
    Some(match spelled {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "rem" => BinOp::Rem,
        "eq" => BinOp::Eq,
        "ne" => BinOp::Ne,
        "lt" => BinOp::Lt,
        "gt" => BinOp::Gt,
        "lte" => BinOp::LtEq,
        "gte" => BinOp::GtEq,
        "and" => BinOp::And,
        "or" => BinOp::Or,
        "bitand" => BinOp::BitAnd,
        "bitor" => BinOp::BitOr,
        "bitxor" => BinOp::BitXor,
        "shl" => BinOp::Shl,
        "shr" => BinOp::Shr,
        _ => return None,
    })
}

fn parse_place(spelled: &str) -> Option<Place> {
    let mut segments = spelled.split('.');
    let head = segments.next()?;
    let local = head.strip_prefix('_')?.parse::<u32>().ok()?;
    let mut place = Place::new(LocalIdx::from_usize(local as usize));
    for segment in segments {
        place.projection = place
            .projection
            .iter()
            .cloned()
            .chain(std::iter::once(parse_projection(segment)?))
            .collect();
    }
    Some(place)
}

fn parse_projection(segment: &str) -> Option<ProjectionElem> {
    if segment == "deref" {
        return Some(ProjectionElem::Deref);
    }
    if let Some(field) = segment.strip_prefix('f') {
        return Some(ProjectionElem::Field(FieldIdx::from_usize(
            field.parse::<usize>().ok()?,
        )));
    }
    if let Some(variant) = segment.strip_prefix('v') {
        return Some(ProjectionElem::Downcast(VariantIdx::from_usize(
            variant.parse::<usize>().ok()?,
        )));
    }
    if let Some(index) = segment.strip_prefix("idx") {
        return Some(ProjectionElem::Index(LocalIdx::from_usize(
            index.parse::<usize>().ok()?,
        )));
    }
    if let Some(rest) = segment.strip_prefix("cidx") {
        let (offset, rest) = rest.split_once(':')?;
        let (min_length, from_end) = rest.split_once(':')?;
        return Some(ProjectionElem::ConstantIndex {
            offset: offset.parse().ok()?,
            min_length: min_length.parse().ok()?,
            from_end: from_end == "1",
        });
    }
    let rest = segment.strip_prefix("sub")?;
    let (from, rest) = rest.split_once(':')?;
    let (to, from_end) = rest.split_once(':')?;
    Some(ProjectionElem::Subslice {
        from: from.parse().ok()?,
        to: to.parse().ok()?,
        from_end: from_end == "1",
    })
}

fn parse_bb(spelled: &str) -> Option<BasicBlockIdx> {
    let raw = spelled.strip_prefix("bb")?;
    let idx = raw.parse::<u32>().ok()?;
    Some(BasicBlockIdx::from_usize(idx as usize))
}

fn parse_def_id(spelled: &str) -> Option<DefId> {
    let (krate, local) = spelled.split_once('.')?;
    Some(DefId::new(
        CrateId::from_usize(krate.parse::<usize>().ok()?),
        LocalDefId::from_usize(local.parse::<usize>().ok()?),
    ))
}

fn parse_v_suffix(spelled: &str) -> Option<VariantIdx> {
    let raw = spelled.strip_prefix('v')?;
    Some(VariantIdx::from_usize(raw.parse::<usize>().ok()?))
}

fn parse_char(spelled: &str) -> Option<char> {
    let inner = spelled.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut chars = inner.chars();
    let first = chars.next()?;
    if first == '\\' {
        let escape = chars.next()?;
        return match escape {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            '0' => Some('\0'),
            '\\' => Some('\\'),
            '\'' => Some('\''),
            _ => None,
        };
    }
    if chars.next().is_some() {
        return None;
    }
    Some(first)
}

// ---------------------------------------------------------------------------
// Kind-wise structural equality (the CO-2 property's equality)
// ---------------------------------------------------------------------------

/// `parse(print(m)) == m`, answered kind-wise: `Ty` handles are
/// arena-allocated (append-only `mk_ty`), so equality decomposes both
/// sides through `ctx`'s `TyKind`s recursively instead of comparing raw
/// handles. Span-insensitive (`.gmir` v1 is span-free) and
/// debug-info-insensitive (v1 rejects non-empty `var_debug_info`).
#[must_use]
pub fn bodies_equal(a: &Body, b: &Body, ctx: &TyCtxMut) -> bool {
    a.owner == b.owner
        && a.arg_count == b.arg_count
        && a.var_debug_info.len() == b.var_debug_info.len()
        && ty_equal(a.return_ty, b.return_ty, ctx)
        && a.locals.len() == b.locals.len()
        && a.locals
            .iter()
            .zip(b.locals.iter())
            .all(|(x, y)| x.mutability == y.mutability && ty_equal(x.ty, y.ty, ctx))
        && a.basic_blocks.len() == b.basic_blocks.len()
        && a.basic_blocks
            .iter()
            .zip(b.basic_blocks.iter())
            .all(|(x, y)| {
                x.statements.len() == y.statements.len()
                    && x.statements
                        .iter()
                        .zip(y.statements.iter())
                        .all(|(s1, s2)| statement_kind_equal(&s1.kind, &s2.kind, ctx))
                    && terminator_kind_equal(&x.terminator.kind, &y.terminator.kind, ctx)
            })
}

fn statement_kind_equal(a: &StatementKind, b: &StatementKind, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (StatementKind::Assign(d1, r1), StatementKind::Assign(d2, r2)) => {
            place_equal(d1, d2) && rvalue_equal(r1, r2, ctx)
        }
        (StatementKind::StorageLive(x), StatementKind::StorageLive(y))
        | (StatementKind::StorageDead(x), StatementKind::StorageDead(y)) => x == y,
        (StatementKind::Nop, StatementKind::Nop) => true,
        _ => false,
    }
}

fn terminator_kind_equal(a: &TerminatorKind, b: &TerminatorKind, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (TerminatorKind::Goto { target: x }, TerminatorKind::Goto { target: y }) => x == y,
        (TerminatorKind::Return, TerminatorKind::Return)
        | (TerminatorKind::Unreachable, TerminatorKind::Unreachable) => true,
        (
            TerminatorKind::SwitchInt {
                discr: d1,
                switch_ty: t1,
                targets: g1,
            },
            TerminatorKind::SwitchInt {
                discr: d2,
                switch_ty: t2,
                targets: g2,
            },
        ) => {
            operand_equal(d1, d2, ctx)
                && ty_equal(*t1, *t2, ctx)
                && g1.otherwise() == g2.otherwise()
                && g1.iter().eq(g2.iter())
        }
        (
            TerminatorKind::Call {
                func: f1,
                args: a1,
                destination: d1,
                target: t1,
                cleanup: c1,
            },
            TerminatorKind::Call {
                func: f2,
                args: a2,
                destination: d2,
                target: t2,
                cleanup: c2,
            },
        ) => {
            operand_equal(f1, f2, ctx)
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2.iter())
                    .all(|(x, y)| operand_equal(x, y, ctx))
                && place_equal(d1, d2)
                && t1 == t2
                && c1 == c2
        }
        (
            TerminatorKind::Assert {
                cond: c1,
                expected: e1,
                target: t1,
                cleanup: k1,
                msg: m1,
            },
            TerminatorKind::Assert {
                cond: c2,
                expected: e2,
                target: t2,
                cleanup: k2,
                msg: m2,
            },
        ) => {
            operand_equal(c1, c2, ctx)
                && e1 == e2
                && t1 == t2
                && k1 == k2
                && assert_msg_equal(m1, m2)
        }
        (
            TerminatorKind::Drop {
                place: p1,
                target: t1,
                cleanup: k1,
            },
            TerminatorKind::Drop {
                place: p2,
                target: t2,
                cleanup: k2,
            },
        ) => place_equal(p1, p2) && t1 == t2 && k1 == k2,
        _ => false,
    }
}

fn assert_msg_equal(a: &AssertMessage, b: &AssertMessage) -> bool {
    match (a, b) {
        (AssertMessage::Overflow(x), AssertMessage::Overflow(y)) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

fn rvalue_equal(a: &Rvalue, b: &Rvalue, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (Rvalue::Use(x), Rvalue::Use(y)) => operand_equal(x, y, ctx),
        (Rvalue::Ref(p1, k1), Rvalue::Ref(p2, k2)) => place_equal(p1, p2) && k1 == k2,
        (Rvalue::BinaryOp(op1, ops1), Rvalue::BinaryOp(op2, ops2)) => {
            op1 == op2
                && operand_equal(&ops1[0], &ops2[0], ctx)
                && operand_equal(&ops1[1], &ops2[1], ctx)
        }
        (Rvalue::UnaryOp(op1, x), Rvalue::UnaryOp(op2, y)) => {
            op1 == op2 && operand_equal(x, y, ctx)
        }
        (Rvalue::Aggregate(k1, ops1), Rvalue::Aggregate(k2, ops2)) => {
            aggregate_kind_equal(k1, k2, ctx)
                && ops1.len() == ops2.len()
                && ops1
                    .iter()
                    .zip(ops2.iter())
                    .all(|(x, y)| operand_equal(x, y, ctx))
        }
        (Rvalue::Discriminant(x), Rvalue::Discriminant(y)) | (Rvalue::Len(x), Rvalue::Len(y)) => {
            place_equal(x, y)
        }
        (Rvalue::Cast(k1, x, t1), Rvalue::Cast(k2, y, t2)) => {
            k1 == k2 && operand_equal(x, y, ctx) && ty_equal(*t1, *t2, ctx)
        }
        (Rvalue::Repeat(x, c1), Rvalue::Repeat(y, c2)) => {
            operand_equal(x, y, ctx) && mir_const_equal(c1, c2, ctx)
        }
        _ => false,
    }
}

fn aggregate_kind_equal(a: &AggregateKind, b: &AggregateKind, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (AggregateKind::Array(x), AggregateKind::Array(y)) => ty_equal(*x, *y, ctx),
        (AggregateKind::Tuple, AggregateKind::Tuple) => true,
        (AggregateKind::Adt(id1, v1, s1), AggregateKind::Adt(id2, v2, s2)) => {
            id1 == id2 && v1 == v2 && substs_equal(*s1, *s2, ctx)
        }
        (AggregateKind::Closure(c1, s1), AggregateKind::Closure(c2, s2)) => {
            c1 == c2 && substs_equal(*s1, *s2, ctx)
        }
        _ => false,
    }
}

fn operand_equal(a: &Operand, b: &Operand, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (Operand::Copy(x), Operand::Copy(y)) | (Operand::Move(x), Operand::Move(y)) => {
            place_equal(x, y)
        }
        (Operand::Constant(x), Operand::Constant(y)) => mir_const_equal(x, y, ctx),
        _ => false,
    }
}

fn mir_const_equal(a: &MirConst, b: &MirConst, ctx: &TyCtxMut) -> bool {
    if !ty_equal(a.ty, b.ty, ctx) {
        return false;
    }
    match (&a.kind, &b.kind) {
        (MirConstKind::Int(x), MirConstKind::Int(y)) => x == y,
        (MirConstKind::Uint(x), MirConstKind::Uint(y)) => x == y,
        (MirConstKind::FloatBits(x), MirConstKind::FloatBits(y)) => x == y,
        (MirConstKind::Bool(x), MirConstKind::Bool(y)) => x == y,
        (MirConstKind::Char(x), MirConstKind::Char(y)) => x == y,
        (MirConstKind::Unit, MirConstKind::Unit) => true,
        (MirConstKind::Error, MirConstKind::Error) => true,
        (MirConstKind::Fn(d1, s1), MirConstKind::Fn(d2, s2)) => {
            d1 == d2 && substs_equal(*s1, *s2, ctx)
        }
        (MirConstKind::ConstRef(d1, s1), MirConstKind::ConstRef(d2, s2)) => {
            d1 == d2 && substs_equal(*s1, *s2, ctx)
        }
        (
            MirConstKind::StaticRef {
                def_id: d1,
                init: i1,
                is_mut: m1,
            },
            MirConstKind::StaticRef {
                def_id: d2,
                init: i2,
                is_mut: m2,
            },
        ) => d1 == d2 && m1 == m2 && mir_const_equal(i1, i2, ctx),
        (MirConstKind::Aggregate(f1), MirConstKind::Aggregate(f2)) => {
            f1.len() == f2.len()
                && f1
                    .iter()
                    .zip(f2.iter())
                    .all(|(x, y)| mir_const_equal(x, y, ctx))
        }
        (
            MirConstKind::Variant {
                adt_id: a1,
                variant_idx: v1,
                fields: f1,
            },
            MirConstKind::Variant {
                adt_id: a2,
                variant_idx: v2,
                fields: f2,
            },
        ) => {
            a1 == a2
                && v1 == v2
                && f1.len() == f2.len()
                && f1
                    .iter()
                    .zip(f2.iter())
                    .all(|(x, y)| mir_const_equal(x, y, ctx))
        }
        (MirConstKind::SizeOf(x), MirConstKind::SizeOf(y)) => ty_equal(*x, *y, ctx),
        _ => false,
    }
}

fn place_equal(a: &Place, b: &Place) -> bool {
    a.local == b.local
        && a.projection.len() == b.projection.len()
        && a.projection.iter().eq(b.projection.iter())
}

fn substs_equal(a: glyim_type::Substitution, b: glyim_type::Substitution, ctx: &TyCtxMut) -> bool {
    let args_a = ctx.substitution_args(a);
    let args_b = ctx.substitution_args(b);
    args_a.len() == args_b.len()
        && args_a
            .iter()
            .zip(args_b.iter())
            .all(|(x, y)| generic_arg_equal(x, y, ctx))
}

fn generic_arg_equal(a: &GenericArg, b: &GenericArg, ctx: &TyCtxMut) -> bool {
    match (a, b) {
        (GenericArg::Ty(x), GenericArg::Ty(y)) => ty_equal(*x, *y, ctx),
        (GenericArg::Lifetime(x), GenericArg::Lifetime(y)) => x == y,
        (GenericArg::Const(x), GenericArg::Const(y)) => {
            x.kind == y.kind && ty_equal(x.ty, y.ty, ctx)
        }
        _ => false,
    }
}

/// Kind-wise `Ty` equality: decompose through `ctx` and compare payloads,
/// recursing on nested `Ty`s (handles are arena-local, never comparable).
fn ty_equal(a: Ty, b: Ty, ctx: &TyCtxMut) -> bool {
    let kind = match (ctx.ty_kind(a), ctx.ty_kind(b)) {
        (x, y) if x == y => return true, // payload-free or handle-identical kinds
        (x, y) => (x, y),
    };
    match kind {
        (TyKind::Ref(r1, i1, m1), TyKind::Ref(r2, i2, m2)) => {
            r1 == r2 && m1 == m2 && ty_equal(*i1, *i2, ctx)
        }
        (TyKind::RawPtr(i1, m1), TyKind::RawPtr(i2, m2)) => m1 == m2 && ty_equal(*i1, *i2, ctx),
        (TyKind::Slice(i1), TyKind::Slice(i2)) => ty_equal(*i1, *i2, ctx),
        (TyKind::Array(i1, c1), TyKind::Array(i2, c2)) => {
            c1.kind == c2.kind && ty_equal(*i1, *i2, ctx) && ty_equal(c1.ty, c2.ty, ctx)
        }
        (TyKind::Tuple(s1), TyKind::Tuple(s2)) => substs_equal(*s1, *s2, ctx),
        (TyKind::Adt(i1, s1), TyKind::Adt(i2, s2)) => i1 == i2 && substs_equal(*s1, *s2, ctx),
        (TyKind::FnDef(i1, s1), TyKind::FnDef(i2, s2)) => i1 == i2 && substs_equal(*s1, *s2, ctx),
        (TyKind::Closure(i1, s1), TyKind::Closure(i2, s2)) => {
            i1 == i2 && substs_equal(*s1, *s2, ctx)
        }
        // Everything else either matched by the head equality above or is
        // genuinely a different kind.
        _ => false,
    }
}
