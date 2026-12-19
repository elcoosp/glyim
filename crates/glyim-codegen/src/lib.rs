//! Crate root.
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

use glyim_core::primitives::{BinOp, UnOp};
use glyim_core::{DefId, FnDefId, IndexVec, TargetInfo};
use glyim_diag::{CompResult, GlyimDiagnostic};
use glyim_layout::{FieldsShape, LayoutComputer, SimpleLayoutComputer, TagEncoding, VariantsShape};
use glyim_mir::*;
use glyim_type::{ConstKind, TyKind};
use glyim_type::{FieldIdx, Substitution, Ty, TyCtx};
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

/// One emit-ready monomorphized body paired with the linker symbol it is
/// defined under (plan §6 M5.3: "backends consume `Vec<CodegenItem>`").
///
/// The symbol is a [`glyim_type::Symbol`] minted by the single mangler —
/// the type-carried replacement for the former `(String, Arc<Body>)`
/// backend input, so a definition and the call sites that resolve it
/// cannot disagree about the spelling.
#[derive(Clone, Debug)]
pub struct CodegenItem {
    symbol: glyim_type::Symbol,
    body: Arc<Body>,
    /// Source-module id of the item's defining def (the same grouping key
    /// `glyim_lower::MonoItemData::source_module` carries), used by
    /// multi-module backends as the codegen-unit partitioning key.
    /// `0` when the producer does not track modules (single-module
    /// backends ignore it; Fat-LTO grouping then degenerates to one
    /// group, which the backend splits up to `--codegen-units`).
    source_module: u32,
}

impl CodegenItem {
    /// Pair a mangler-minted symbol with the monomorphized body it names.
    #[must_use]
    pub fn new(symbol: glyim_type::Symbol, body: Arc<Body>) -> Self {
        Self {
            symbol,
            body,
            source_module: 0,
        }
    }

    /// Set the source-module id (codegen-unit partitioning key) for this item.
    #[must_use]
    pub fn with_source_module(mut self, source_module: u32) -> Self {
        self.source_module = source_module;
        self
    }

    /// The source-module id this item was defined in (partitioning key).
    #[must_use]
    pub fn source_module(&self) -> u32 {
        self.source_module
    }

    /// The linker-visible symbol this body is defined under.
    #[must_use]
    pub fn symbol(&self) -> &glyim_type::Symbol {
        &self.symbol
    }

    /// The monomorphized body.
    #[must_use]
    pub fn body(&self) -> &Arc<Body> {
        &self.body
    }
}

/// `CodegenBackend`.
pub trait CodegenBackend {
    /// name.
    fn name(&self) -> &'static str;
    /// generate.
    fn generate(&self, items: &[CodegenItem], output: &Path) -> CompResult<()>;
    /// `generate_function`.
    fn generate_function(&self, body: &Arc<Body>) -> CompResult<Vec<u8>>;
}

/// Layout provider for computing field offsets and sizes.
pub trait LayoutProvider {
    /// `field_offset`.
    fn field_offset(&self, ty: Ty, field_idx: FieldIdx) -> u64;
    /// `size_of`.
    fn size_of(&self, ty: Ty) -> u64;
    /// `variant_type`.
    fn variant_type(&self, enum_ty: Ty, variant_idx: VariantIdx) -> Ty;
    /// Byte offset of a downcasted enum variant's data payload from the start
    /// of the enum value. For enums using a *direct* discriminant tag, the tag
    /// occupies the leading bytes and variant data begins at `tag_size`; for
    /// single-variant types and niche-encoded enums the data overlaps the tag,
    /// so the offset is 0. Used by `Downcast` projections (plan §20.1).
    fn tag_offset(&self, ty: Ty) -> u64;
}

/// Shared handle to the pipeline-published `TyCtx`. Matches
/// `glyim_db::TyCtxHandle` structurally; declared locally so this crate does
/// not take a dependency on `glyim-db` (which would invert the crate layering
/// and risk a cycle, since the pipeline builds both). Any
/// `Arc<RwLock<Option<Arc<TyCtx>>>>` the pipeline publishes is assignment-
/// compatible.
pub type TyCtxHandle = std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<TyCtx>>>>;

/// Real layout provider using glyim-layout.
///
/// Holds a `TyCtxHandle` (a shared, pipeline-published `RwLock<Option<Arc<TyCtx>>>`)
/// rather than an owned `Arc<TyCtx>`. The handle lets the provider resolve the
/// *live* type context at each layout query, so a backend constructed before
/// the pipeline has run still sees the real (post-typeck) `TyCtx` by the time
/// `generate` is invoked. Without this, an early-constructed backend captured
/// an empty `TyCtxMut::new(..).freeze()` and every `layout_of` read past the
/// end of the empty arena (`type_arena::ty_kind` OOB).
struct GlyimLayoutProvider {
    ty_ctx: TyCtxHandle,
    target: TargetInfo,
}

impl GlyimLayoutProvider {
    /// Resolve the current `Arc<TyCtx>` from the handle, or `None` if the
    /// pipeline has not yet published one.
    fn ctx(&self) -> Option<Arc<TyCtx>> {
        self.ty_ctx.read().ok().and_then(|g| g.clone())
    }
}

impl LayoutProvider for GlyimLayoutProvider {
    fn field_offset(&self, ty: Ty, field_idx: FieldIdx) -> u64 {
        let Some(ctx) = self.ctx() else {
            tracing::warn!("Layout computation failed: TyCtx not published");
            return 0;
        };
        let computer = SimpleLayoutComputer::new(ctx.as_ref(), self.target.clone());
        if let Ok(layout) = computer.layout_of(ty) {
            match layout.fields {
                FieldsShape::Arbitrary { ref offsets } => {
                    if field_idx.index() < offsets.len() {
                        offsets[field_idx].as_u64()
                    } else {
                        0
                    }
                }
                FieldsShape::Primitive => 0,
                FieldsShape::Array { stride, count: _ } => {
                    u64::from(field_idx.to_raw()) * stride.as_u64()
                }
            }
        } else {
            tracing::warn!("Layout computation failed for field offset");
            0
        }
    }

    fn size_of(&self, ty: Ty) -> u64 {
        let Some(ctx) = self.ctx() else {
            tracing::warn!("Layout computation failed: TyCtx not published");
            return 0;
        };
        let computer = SimpleLayoutComputer::new(ctx.as_ref(), self.target.clone());
        if let Ok(layout) = computer.layout_of(ty) {
            layout.size.as_u64()
        } else {
            tracing::warn!("Layout computation failed for size");
            0
        }
    }

    fn variant_type(&self, enum_ty: Ty, variant_idx: VariantIdx) -> Ty {
        use glyim_type::TyKind;
        let Some(ctx) = self.ctx() else {
            return Ty::UNKNOWN;
        };
        match ctx.ty_kind(enum_ty) {
            TyKind::Adt(adt_id, _substs) => ctx.variant_type(*adt_id, variant_idx.to_raw()),
            _ => Ty::UNKNOWN,
        }
    }

    fn tag_offset(&self, ty: Ty) -> u64 {
        let Some(ctx) = self.ctx() else {
            tracing::warn!("Layout computation failed: TyCtx not published");
            return 0;
        };
        let computer = SimpleLayoutComputer::new(ctx.as_ref(), self.target.clone());
        if let Ok(layout) = computer.layout_of(ty) {
            if let VariantsShape::Multiple {
                tag_encoding: TagEncoding::Direct,
                tag_size,
                ..
            } = &layout.variants
            {
                tag_size.as_u64()
            } else {
                0
            }
        } else {
            0
        }
    }
}

/// Optimization level for the bytecode backend.
///
/// The default is `O0`, which emits exactly what the lowering produces (no
/// transforms) so existing byte-exact tests remain stable. Levels `O1` and
/// above additionally run the peephole pass (see [`BytecodeBackend::peephole`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptLevel {
    /// No optimization: emit lowering output verbatim.
    #[default]
    O0,
    /// Peephole optimizations: constant folding and trivial dead-code removal.
    O1,
    /// Same passes as `O1` (higher levels reserved for future pipeline stages).
    O2,
    /// Same passes as `O1` (highest reserved level).
    O3,
}

/// `BytecodeBackend`.
pub struct BytecodeBackend {
    string_table: RefCell<Vec<String>>,
    /// T190-PATCHED [BC-7]: side index for `string_table`, avoiding the
    /// previous O(n) linear scan on every string constant intern (which
    /// was O(consts^2) codegen time for a program with many literals).
    string_index: RefCell<rustc_hash::FxHashMap<String, u32>>,
    fn_table: RefCell<Vec<(FnDefId, Substitution)>>,
    layout_provider: Box<dyn LayoutProvider>,
    /// Shared handle to the pipeline-published `TyCtx`. Reading through the
    /// handle (rather than holding an owned `Arc<TyCtx>`) lets a backend
    /// constructed *before* the pipeline runs still see the real, post-typeck
    /// context by the time `generate_function` executes. See
    /// [`GlyimLayoutProvider`] for the failure mode this avoids.
    ty_ctx: Option<TyCtxHandle>,
    /// Optimization level (default `O0`). Higher levels run the peephole pass.
    opt_level: OptLevel,
}

impl BytecodeBackend {
    /// Construct with a shared pipeline `TyCtxHandle`. Preferred entry point:
    /// the backend resolves the live `TyCtx` at each call, so it works
    /// regardless of whether the pipeline has published it yet.
    pub fn with_ty_ctx_handle(handle: TyCtxHandle, target: TargetInfo) -> Self {
        Self {
            string_table: RefCell::new(Vec::new()),
            string_index: RefCell::new(rustc_hash::FxHashMap::default()),
            fn_table: RefCell::new(Vec::new()),
            layout_provider: Box::new(GlyimLayoutProvider {
                ty_ctx: handle.clone(),
                target: target.clone(),
            }),
            ty_ctx: Some(handle),
            opt_level: OptLevel::O0,
        }
    }

    /// Construct with an owned `Arc<TyCtx>` (test convenience). The backend
    /// installs the context into a private handle internally, so `ty_ctx`
    /// reads behave identically to the `with_ty_ctx_handle` path.
    #[must_use]
    pub fn with_ty_ctx(ctx: Arc<TyCtx>, target: TargetInfo) -> Self {
        let handle: TyCtxHandle = std::sync::Arc::new(std::sync::RwLock::new(Some(ctx)));
        Self::with_ty_ctx_handle(handle, target)
    }

    /// Resolve the current `Arc<TyCtx>` from the handle, or `None` if the
    /// pipeline has not published it yet.
    /// RT-13: the ELEMENT type of an array/slice container type. The index
    /// stride must use the element size, not the container size (which gave
    /// `[i32; 4]` a stride of 16 and made every `a[i]` read neighbouring
    /// memory). Falls back to `container` if it is not an array/slice.
    fn element_ty_of(&self, container: Ty) -> Ty {
        if let Some(ctx) = self.resolve_ty_ctx() {
            match ctx.ty_kind(container) {
                glyim_type::TyKind::Array(elem, _) | glyim_type::TyKind::Slice(elem) => *elem,
                _ => container,
            }
        } else {
            container
        }
    }

    fn resolve_ty_ctx(&self) -> Option<Arc<TyCtx>> {
        self.ty_ctx
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|g| g.clone()))
    }

    /// The signedness of a 128-bit integer primitive: `Some(false)` for
    /// `i128`, `Some(true)` for `u128`, `None` for every other type. Wide
    /// constants travel under the dedicated
    /// `OP_LOAD_CONST_I128`/`OP_LOAD_CONST_U128` opcodes (16-byte payloads)
    /// and the VM carries `Value::Int128`/`Uint128`, so the full width (and
    /// the unsigned comparison/division semantics) survives. The choice
    /// follows the *type*, not the constant kind: a `u128` literal lowered as
    /// `MirConstKind::Int` must still load as unsigned.
    fn wide_int_unsigned(&self, ty: Ty) -> Option<bool> {
        use glyim_core::primitives::{IntTy, UintTy};
        self.resolve_ty_ctx().and_then(|ctx| {
            // `try_ty_kind`: a body minted against a different TyCtx (unit
            // tests publish a fresh arena) must not panic the guard.
            match ctx.try_ty_kind(ty) {
                Some(TyKind::Int(IntTy::I128)) => Some(false),
                Some(TyKind::Uint(UintTy::U128)) => Some(true),
                _ => None,
            }
        })
    }

    /// Map a cast's target type onto the VM's [`glyim_bytecode_vm::CastTarget`]
    /// primitive code — the second `OP_CAST` operand byte. Non-primitive or
    /// unresolvable targets (no published `TyCtx`, `Ty::UNKNOWN`) map to
    /// [`glyim_bytecode_vm::CastTarget::Unknown`], over which the VM's casts
    /// are the identity (the interpreter's own value-level fallback).
    fn cast_target_of(&self, ty: Ty) -> glyim_bytecode_vm::CastTarget {
        use glyim_bytecode_vm::CastTarget;
        use glyim_core::primitives::{FloatTy, IntTy, UintTy};
        let Some(ctx) = self.resolve_ty_ctx() else {
            return CastTarget::Unknown;
        };
        match ctx.ty_kind(ty) {
            TyKind::Int(IntTy::I8) => CastTarget::I8,
            TyKind::Int(IntTy::I16) => CastTarget::I16,
            TyKind::Int(IntTy::I32) => CastTarget::I32,
            TyKind::Int(IntTy::I64) => CastTarget::I64,
            TyKind::Int(IntTy::Isize) => CastTarget::Isize,
            TyKind::Uint(UintTy::U8) => CastTarget::U8,
            TyKind::Uint(UintTy::U16) => CastTarget::U16,
            TyKind::Uint(UintTy::U32) => CastTarget::U32,
            TyKind::Uint(UintTy::U64) => CastTarget::U64,
            TyKind::Uint(UintTy::Usize) => CastTarget::Usize,
            TyKind::Int(IntTy::I128) => CastTarget::I128,
            TyKind::Uint(UintTy::U128) => CastTarget::U128,
            TyKind::Float(FloatTy::F32) => CastTarget::F32,
            TyKind::Float(FloatTy::F64) => CastTarget::F64,
            TyKind::Bool => CastTarget::Bool,
            TyKind::Char => CastTarget::Char,
            _ => CastTarget::Unknown,
        }
    }

    /// `with_opt_level`.
    #[must_use]
    pub fn with_opt_level(mut self, level: OptLevel) -> Self {
        self.opt_level = level;
        self
    }

    /// `with_layout_provider`.
    #[must_use]
    pub fn with_layout_provider(mut self, provider: Box<dyn LayoutProvider>) -> Self {
        self.layout_provider = provider;
        self
    }

    fn emit_place_address(
        &self,
        bc: &mut Vec<u8>,
        place: &Place,
        local_tys: &IndexVec<LocalIdx, LocalDecl>,
    ) -> CompResult<()> {
        if place.projection.is_empty() {
            bc.push(OP_LOAD_LOCAL_ADDR);
            bc.extend_from_slice(&place.local.to_raw().to_le_bytes());
            return Ok(());
        }

        bc.push(OP_LOAD_LOCAL_ADDR);
        bc.extend_from_slice(&place.local.to_raw().to_le_bytes());

        let local_idx = place.local.to_raw() as usize;
        assert!(
            local_idx < local_tys.len(),
            "local index out of bounds: {} (len={})",
            local_idx,
            local_tys.len()
        );
        let mut current_ty = local_tys[place.local].ty;

        for proj in &place.projection {
            match proj {
                ProjectionElem::Deref => {
                    bc.push(OP_DEREF);
                    current_ty = if let Some(ctx) = self.resolve_ty_ctx() {
                        match ctx.ty_kind(current_ty) {
                            glyim_type::TyKind::Ref(_, inner, _)
                            | glyim_type::TyKind::RawPtr(inner, _) => *inner,
                            _ => Ty::UNKNOWN,
                        }
                    } else {
                        Ty::UNKNOWN
                    };
                }
                ProjectionElem::Field(idx) => {
                    let offset = self.layout_provider.field_offset(current_ty, *idx);
                    bc.push(OP_LOAD_CONST);
                    bc.extend_from_slice(&(offset as i64).to_le_bytes());
                    bc.push(OP_ADD);
                }
                ProjectionElem::Index(local) => {
                    let elem_size = self.layout_provider.size_of(self.element_ty_of(current_ty));
                    if elem_size == 0 {
                        // ZST array/slice element: every element aliases the same
                        // base address, so the byte offset is always 0. This is
                        // *deliberately* correct, not an accident: adding 0 to the
                        // base pointer is the right address for any index.
                        //
                        // However, indexing must still *bounds-check* and panic on an
                        // out-of-range access, matching non-ZST semantics — a ZST
                        // index must not silently accept `a[999]` on `[Z; 3]`.
                        // Emit `index < len` and trap when it fails (the trap
                        // sentinel block is the same one used by `OP_JUMP_IF` /
                        // `Assert` for an unreachable/panic target).
                        bc.push(OP_LOAD_LOCAL);
                        bc.extend_from_slice(&local.to_raw().to_le_bytes());
                        let kind_owned: Option<TyKind> = self
                            .resolve_ty_ctx()
                            .map(|ctx| ctx.ty_kind(current_ty).clone());
                        match kind_owned.as_ref() {
                            Some(TyKind::Array(_, len_const)) => {
                                let n = match &len_const.kind {
                                    ConstKind::Uint(n) => *n as i64,
                                    ConstKind::Int(n) => *n as i64,
                                    _ => 0,
                                };
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&n.to_le_bytes());
                            }
                            Some(TyKind::Slice(_)) => {
                                bc.push(OP_LEN);
                                bc.extend_from_slice(&place.local.to_raw().to_le_bytes());
                            }
                            _ => {
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&0i64.to_le_bytes());
                            }
                        }
                        bc.push(OP_LT);
                        bc.push(OP_ASSERT);
                        bc.push(1u8); // expected: index < len must hold
                        bc.extend_from_slice(
                            &BasicBlockIdx::from_usize(u32::MAX as usize)
                                .to_raw()
                                .to_le_bytes(),
                        );
                        // Address is base + 0 for a ZST element.
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&0i64.to_le_bytes());
                        bc.push(OP_ADD);
                    } else {
                        bc.push(OP_LOAD_LOCAL);
                        bc.extend_from_slice(&local.to_raw().to_le_bytes());
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&(elem_size as i64).to_le_bytes());
                        bc.push(OP_MUL);
                        bc.push(OP_ADD);
                    }
                    current_ty = if let Some(ctx) = self.resolve_ty_ctx() {
                        match ctx.ty_kind(current_ty) {
                            glyim_type::TyKind::Array(elem, _)
                            | glyim_type::TyKind::Slice(elem) => *elem,
                            _ => Ty::UNKNOWN,
                        }
                    } else {
                        Ty::UNKNOWN
                    };
                }
                ProjectionElem::Downcast(_) => {
                    // Downcast to an enum variant. For a *direct*-tagged enum
                    // the discriminant tag occupies the leading `tag_size`
                    // bytes, so the variant's data payload begins at that
                    // offset; subsequent `Field` projections must be relative
                    // to the data region. Niche-encoded enums and
                    // single-variant types overlap the tag, so the offset is 0
                    // (plan §20.1).
                    let tag_off = self.layout_provider.tag_offset(current_ty);
                    if tag_off != 0 {
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&(tag_off as i64).to_le_bytes());
                        bc.push(OP_ADD);
                    }
                }
                ProjectionElem::ConstantIndex {
                    offset,
                    min_length: _,
                    from_end,
                } => {
                    let elem_size = self.layout_provider.size_of(self.element_ty_of(current_ty));
                    let index_val = if *from_end {
                        // For arrays the length is known at compile time, so the
                        // from-end index can be resolved to a constant offset.
                        if let Some(ctx) = self.resolve_ty_ctx() {
                            if let TyKind::Array(_, const_val) = ctx.ty_kind(current_ty) {
                                let n = match &const_val.kind {
                                    ConstKind::Uint(n) => *n as u64,
                                    ConstKind::Int(n) => *n as u64,
                                    _ => 0,
                                };
                                n.saturating_sub(*offset)
                            } else {
                                // For slices the length is only known at runtime
                                // (the `len` field of the fat pointer). Emit a
                                // runtime `actual_offset = runtime_len - offset`
                                // scaled by the element size, matching the
                                // established Index(local) accumulator idiom:
                                // the base address is already on the stack, we
                                // push the slice value, read its len, subtract
                                // the offset, scale by elem_size, and add to the
                                // base. (The `glyim-bytecode-vm` VM executes
                                // this shape end to end: the `vm_interp_diff`
                                // differential runs emitted modules through it
                                // against the MIR interpreter, and the
                                // golden-pattern tests still assert the emitted
                                // opcodes.)
                                let slice_local = place.local;
                                bc.push(OP_LEN);
                                bc.extend_from_slice(&slice_local.to_raw().to_le_bytes());
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&(*offset as i64).to_le_bytes());
                                bc.push(OP_SUB);
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&(elem_size as i64).to_le_bytes());
                                bc.push(OP_MUL);
                                bc.push(OP_ADD);
                                current_ty = if let Some(ctx) = self.resolve_ty_ctx() {
                                    match ctx.ty_kind(current_ty) {
                                        TyKind::Slice(elem) => *elem,
                                        _ => Ty::UNKNOWN,
                                    }
                                } else {
                                    Ty::UNKNOWN
                                };
                                continue;
                            }
                        } else {
                            *offset
                        }
                    } else {
                        *offset
                    };
                    let byte_offset = index_val * elem_size;
                    bc.push(OP_LOAD_CONST);
                    bc.extend_from_slice(&(byte_offset as i64).to_le_bytes());
                    bc.push(OP_ADD);
                    current_ty = Ty::UNKNOWN;
                }
                ProjectionElem::Subslice {
                    from,
                    to: _,
                    from_end: _,
                } => {
                    let elem_size = self.layout_provider.size_of(self.element_ty_of(current_ty));
                    let byte_offset = *from * elem_size;
                    bc.push(OP_LOAD_CONST);
                    bc.extend_from_slice(&(byte_offset as i64).to_le_bytes());
                    bc.push(OP_ADD);
                }
            }
        }
        Ok(())
    }

    /// BC-JUMP-FIX: like [`generate_function`], but also returns the
    /// per-basic-block byte-offset table.
    ///
    /// The emitter writes jump targets as **block indices**
    /// (`emit_terminator`'s `Goto` arm: `bc.extend(target.to_raw()...)`), and
    /// the golden tests assert that encoding. The VM's `resolve_target`,
    /// however, only interprets a target as a block index when the function's
    /// `block_offsets` table is non-empty; otherwise it treats the target as a
    /// raw byte offset. The emitter previously never produced the table, so
    /// **every jump through the emitter→VM path landed at the wrong byte**.
    /// Straight-line programs (the only ones the tests ran through the VM) hid
    /// this. Callers that execute emitted bytecode on the VM must use this
    /// method and pass the offsets to `Function::with_blocks`.
    ///
    /// NOTE: offsets are recorded before the peephole pass, which can change
    /// byte lengths. Accurate at `OptLevel::O0` (the default); callers running
    /// with optimizations enabled should not rely on the offsets.
    pub fn generate_function_with_blocks(
        &self,
        body: &Arc<Body>,
    ) -> CompResult<(Vec<u8>, Vec<usize>)> {
        let mut bc = Vec::new();
        let mut block_offsets = Vec::with_capacity(body.basic_blocks.len());
        for block in body.basic_blocks.iter() {
            block_offsets.push(bc.len());
            for stmt in &block.statements {
                self.emit_statement(&mut bc, &stmt.kind, &body.locals)?;
            }
            self.emit_terminator(&mut bc, &block.terminator.kind, &body.locals)?;
        }
        if self.opt_level != OptLevel::O0 {
            self.peephole(&mut bc);
        }
        Ok((bc, block_offsets))
    }

    fn intern_string(&self, s: &str) -> u32 {
        // T190-PATCHED [BC-7]: side FxHashMap for O(1) lookup. The previous
        // linear scan was O(consts²) codegen time — every new string
        // literal rescanned every previously-interned one, so a program
        // with 10k distinct literals paid ~50M comparisons.
        let mut index = self.string_index.borrow_mut();
        if let Some(&idx) = index.get(s) {
            return idx;
        }
        let mut table = self.string_table.borrow_mut();
        table.push(s.to_string());
        let idx = (table.len() - 1) as u32;
        index.insert(s.to_string(), idx);
        idx
    }

    fn intern_fn(&self, def_id: FnDefId, substs: Substitution) -> u32 {
        let mut table = self.fn_table.borrow_mut();
        for (i, (id, s)) in table.iter().enumerate() {
            if *id == def_id && *s == substs {
                return i as u32;
            }
        }
        table.push((def_id, substs));
        (table.len() - 1) as u32
    }
}

pub(crate) const OP_LOAD_CONST: u8 = 0x01;
pub(crate) const OP_ADD: u8 = 0x02;
pub(crate) const OP_SUB: u8 = 0x03;
pub(crate) const OP_MUL: u8 = 0x04;
pub(crate) const OP_DIV: u8 = 0x05;
pub(crate) const OP_REM: u8 = 0x06;
pub(crate) const OP_EQ: u8 = 0x07;
pub(crate) const OP_NE: u8 = 0x08;
pub(crate) const OP_LT: u8 = 0x09;
pub(crate) const OP_GT: u8 = 0x0A;
pub(crate) const OP_LE: u8 = 0x0B;
pub(crate) const OP_GE: u8 = 0x0C;
pub(crate) const OP_AND: u8 = 0x0D;
pub(crate) const OP_OR: u8 = 0x0E;
pub(crate) const OP_NOT: u8 = 0x0F;
pub(crate) const OP_NEG: u8 = 0x10;
pub(crate) const OP_BITAND: u8 = 0x11;
pub(crate) const OP_BITOR: u8 = 0x12;
pub(crate) const OP_BITXOR: u8 = 0x13;
pub(crate) const OP_SHL: u8 = 0x14;
pub(crate) const OP_SHR: u8 = 0x15;
pub(crate) const OP_LOAD_LOCAL: u8 = 0x16;
pub(crate) const OP_STORE_LOCAL: u8 = 0x17;
pub(crate) const OP_RETURN: u8 = 0x18;
pub(crate) const OP_JUMP_IF: u8 = 0x19;
pub(crate) const OP_JUMP: u8 = 0x1A;
pub(crate) const OP_CALL: u8 = 0x1B;
pub(crate) const OP_CAST: u8 = 0x1C;
pub(crate) const OP_AGGREGATE: u8 = 0x1D;
pub(crate) const OP_DISCRIMINANT: u8 = 0x1E;
pub(crate) const OP_LEN: u8 = 0x1F;
pub(crate) const OP_SWITCH_INT: u8 = 0x20;
pub(crate) const OP_ASSERT: u8 = 0x21;
pub(crate) const OP_CALL_INDIRECT: u8 = 0x22;
/// `OP_LOAD_CONST_F64`: push a 64-bit float constant as raw `f64` bits.
///
/// Float constants previously shared the integer `OP_LOAD_CONST`, which made
/// the constant stream type-erased: the VM had no way to know an operand was
/// a float, so it executed float arithmetic as *integer* arithmetic over the
/// raw bit patterns. A distinct opcode gives the constant stream its type
/// back (and let the peephole pass drop the `const_is_int` side-record it
/// needed to avoid mis-folding float constants).
pub(crate) const OP_LOAD_CONST_F64: u8 = 0x23;
/// `OP_LOAD_CONST_STR`: push a byte string resolved from the module's string
/// pool. String constants previously pushed the interner *index* under the
/// integer `OP_LOAD_CONST` — equality-by-index only worked while the pool
/// lived in the same process, and the payload was unrecoverable from the
/// artifact. Under its own opcode, the index is explicitly a pool reference
/// that `generate_module_image` ships alongside (the image's string-pool
/// section, `Module::strings` on the VM side).
pub(crate) const OP_LOAD_CONST_STR: u8 = 0x24;
/// `OP_LOAD_CONST_I128`: push a 128-bit signed integer constant (16-byte
/// little-endian payload). A distinct opcode keeps every existing 8-byte
/// `OP_LOAD_CONST` stream byte-identical.
pub(crate) const OP_LOAD_CONST_I128: u8 = 0x25;
/// `OP_LOAD_CONST_U128`: push a 128-bit unsigned integer constant (16-byte
/// little-endian payload).
pub(crate) const OP_LOAD_CONST_U128: u8 = 0x26;
pub(crate) const OP_LOAD_LOCAL_ADDR: u8 = 0x29;
pub(crate) const OP_STORE_FIELD: u8 = 0x2A;
pub(crate) const OP_DEREF: u8 = 0x2B;
pub(crate) const OP_DROP: u8 = 0x2C;
pub(crate) const OP_REPEAT: u8 = 0x2D;
pub(crate) const OP_TRAP: u8 = 0xFF;

/// Fold two integer constants through an integer binary opcode, returning the
/// wrapped result if the opcode is a foldable integer arithmetic/logic op.
///
/// Wrapping arithmetic matches the bytecode runtime's `i64` semantics, so the
/// folded constant is exactly what a runtime `OP_BINOP` would have produced.
/// Division by zero is not foldable (returns `None`) because the runtime traps
/// on it rather than returning a wrapped value.
fn fold_int_binop(op: u8, a: i64, b: i64) -> Option<i64> {
    use std::ops::{BitAnd, BitOr, BitXor, Rem};
    let r = match op {
        OP_ADD => a.wrapping_add(b),
        OP_SUB => a.wrapping_sub(b),
        OP_MUL => a.wrapping_mul(b),
        OP_DIV => a.checked_div(b)?,
        OP_REM => a.rem(b),
        OP_EQ => i64::from(a == b),
        OP_NE => i64::from(a != b),
        OP_LT => i64::from(a < b),
        OP_GT => i64::from(a > b),
        OP_LE => i64::from(a <= b),
        OP_GE => i64::from(a >= b),
        OP_AND => i64::from(a != 0 && b != 0),
        OP_OR => i64::from(a != 0 || b != 0),
        OP_BITAND => a.bitand(b),
        OP_BITOR => a.bitor(b),
        OP_BITXOR => a.bitxor(b),
        OP_SHL => a.wrapping_shl(b as u32),
        OP_SHR => a.wrapping_shr(b as u32),
        _ => return None,
    };
    Some(r)
}

impl CodegenBackend for BytecodeBackend {
    fn name(&self) -> &'static str {
        "bytecode"
    }

    fn generate(&self, items: &[CodegenItem], output: &Path) -> CompResult<()> {
        let mut module_bytes: Vec<u8> = Vec::new();
        for item in items {
            let body = item.body();
            let fn_bytes = self.generate_function(body)?;
            module_bytes.extend_from_slice(&fn_bytes);
        }
        std::fs::write(output, &module_bytes).map_err(|e| {
            vec![GlyimDiagnostic::internal_error(format!(
                "failed to write bytecode output to {}: {}",
                output.display(),
                e
            ))]
        })?;
        Ok(())
    }

    fn generate_function(&self, body: &Arc<Body>) -> CompResult<Vec<u8>> {
        Ok(self.generate_function_with_blocks(body)?.0)
    }
}

impl BytecodeBackend {
    /// Assemble a loadable `glyim.module-image/1` module over a whole body
    /// set.
    ///
    /// [`CodegenBackend::generate`] concatenates every body's instruction
    /// stream into one file — bytes no loader can execute (no function
    /// table, no entry point, no per-body boundaries). This method is the
    /// sanctioned multi-function path: it emits every body, resolves the
    /// emitter's `fn_table` index space into the module's function vector,
    /// records each body's block-offset table (so the VM resolves jump and
    /// call-resume targets by block index), and encodes the container the
    /// VM crate defines (`glyim_bytecode_vm::encode_module`). Consumers
    /// hand the bytes to `glyim_bytecode_vm::decode_module` and run the
    /// decoded module — see the `vm_interp_diff` differential tests.
    ///
    /// Assembly rules:
    /// - a body whose `owner` matches a `fn_table` slot occupies that slot
    ///   (that is the index every `OP_CALL` pushes);
    /// - a body no other body references (typically `main`) is appended
    ///   after the interned slots, in emission order;
    /// - the entry is the first body named `main`, else the first function.
    ///
    /// # Errors
    ///
    /// Refuses (explicit `internal_error` diagnostics, never a silent
    /// broken artifact):
    /// - any opt level above [`OptLevel::O0`] — block-offset tables are
    ///   recorded before the peephole pass (see
    ///   [`BytecodeBackend::generate_function_with_blocks`]), so assembled
    ///   jump targets would be wrong at `O1`+;
    /// - an empty body set — the image would decode to an unrunnable
    ///   module;
    /// - an ambiguous fn table: two slots interned for the same `FnDefId`
    ///   under different substitutions (a generic callee called at two
    ///   instantiations) cannot be mapped back to the one emitted body
    ///   without a substitution-aware body identity this emitter does not
    ///   carry.
    pub fn generate_module_image(&self, items: &[CodegenItem]) -> CompResult<Vec<u8>> {
        if self.opt_level != OptLevel::O0 {
            return Err(vec![GlyimDiagnostic::internal_error(
                "module image assembly requires OptLevel::O0: block-offset \
                 tables are recorded before the peephole pass, so assembled \
                 jump targets would be wrong at higher levels",
            )]);
        }
        if items.is_empty() {
            return Err(vec![GlyimDiagnostic::internal_error(
                "module image assembly requires at least one body; an image \
                 with no functions cannot decode into a runnable module",
            )]);
        }

        // Emit every body in the given order. `generate_function_with_blocks`
        // records each block's byte offset and resets the per-function
        // peephole bookkeeping itself.
        let mut emitted: Vec<(DefId, Vec<u8>, Vec<usize>, usize, usize)> = Vec::new();
        for item in items {
            let body = item.body();
            let (code, block_offsets) = self.generate_function_with_blocks(body)?;
            emitted.push((
                body.owner,
                code,
                block_offsets,
                body.locals.len(),
                body.arg_count,
            ));
        }

        // Resolve the fn-table index space. The table is in index order
        // (interning appends), so slot `i` is exactly what `OP_CALL` pushes.
        // Fn ids travel as `LocalDefId::to_raw()` (the interpreter's
        // callee-resolution convention), so slots match bodies through the
        // owner's local id.
        let fn_table = self.fn_table.borrow().clone();
        let local_of = |owner: DefId| owner.local_id.to_raw();
        let mut interned_counts: rustc_hash::FxHashMap<u32, usize> =
            rustc_hash::FxHashMap::default();
        for (def_id, _substs) in &fn_table {
            *interned_counts.entry(def_id.to_raw()).or_insert(0) += 1;
        }
        if let Some((raw, count)) = interned_counts.iter().find(|(_, c)| **c > 1) {
            return Err(vec![GlyimDiagnostic::internal_error(format!(
                "module image assembly is ambiguous: fn table holds {count} \
                 substitution slots for one body (local def id {raw}); a \
                 generic callee called at several instantiations needs \
                 substitution-aware body identity this emitter does not carry"
            ))]);
        }

        // Placement: a body whose owner matches a fn-table slot occupies
        // that slot (the index every `OP_CALL` pushes); bodies nobody
        // references (typically `main`) are appended after the interned
        // slots, in emission order. The entry is the first body named
        // `main` — a called `main` would own a slot, so the entry is
        // whatever position the body landed at.
        let mut slots: Vec<Option<glyim_bytecode_vm::Function>> = vec![None; fn_table.len()];
        let mut appended: Vec<glyim_bytecode_vm::Function> = Vec::new();
        let mut entry: Option<usize> = None;
        for (item, (owner, code, block_offsets, n_locals, arg_count)) in items.iter().zip(emitted) {
            let symbol = item.symbol().as_str();
            let function =
                glyim_bytecode_vm::Function::with_blocks(code, n_locals, arg_count, block_offsets);
            let position = match fn_table
                .iter()
                .position(|(def_id, _)| def_id.to_raw() == local_of(owner))
            {
                Some(i) => {
                    slots[i] = Some(function);
                    i
                }
                None => {
                    appended.push(function);
                    fn_table.len() + appended.len() - 1
                }
            };
            if symbol == "main" && entry.is_none() {
                entry = Some(position);
            }
        }
        let entry = entry.unwrap_or(0);

        let functions: Vec<glyim_bytecode_vm::Function> =
            slots.into_iter().flatten().chain(appended).collect();
        // Ship the string pool alongside: every `OP_LOAD_CONST_STR` this
        // emission wrote is an index into this table, so the image is
        // self-contained (before the pool travelled in the image, string
        // payloads were unrecoverable from the artifact).
        let strings = self.string_table.borrow().clone();
        let module = glyim_bytecode_vm::Module::with_strings(functions, strings, entry);
        let image = glyim_bytecode_vm::encode_module(&module);
        tracing::debug!(
            functions = module.functions.len(),
            bytes = image.len(),
            "module image assembled"
        );
        Ok(image)
    }

    /// Run the peephole optimization pass over the emitted bytecode stream.
    ///
    /// Implemented on a width-aware decoded form (see [`decode_bytecode`]) so it
    /// never misreads operand bytes as opcodes.
    ///
    /// Two always-semantics-preserving rules:
    /// 1. **Integer constant folding**: `LOAD_CONST a; LOAD_CONST b; BINOP` where
    ///    `a`/`b` are integer-typed constants is collapsed to `LOAD_CONST (a OP b)`.
    /// 2. **Double-negation cancellation**: `OP_NEG; OP_NEG` is removed (identity
    ///    for all numeric types).
    ///
    /// Type safety needs no side-record: float constants travel under
    /// [`OP_LOAD_CONST_F64`] (never under [`OP_LOAD_CONST`]), so an
    /// `OP_LOAD_CONST` pair is integer-typed by construction and a
    /// float/string constant can never be mis-folded. Float folding is
    /// deliberately *not* implemented: folding changes NaN/precision edges,
    /// and the pass only ever rewrites what its rules prove.
    fn peephole(&self, bc: &mut Vec<u8>) {
        let instrs = decode_bytecode(bc);
        let mut out: Vec<Instr> = Vec::with_capacity(instrs.len());
        let mut k = 0usize;
        while k < instrs.len() {
            let op = instrs[k].op;
            if op == OP_LOAD_CONST {
                let Some(v) = le_i64(&instrs[k].operand) else {
                    // Truncated LOAD_CONST operand: keep the original
                    // instruction rather than panicking on a short slice
                    // (micro-debt: the previous `operand[..8].try_into()
                    // .unwrap()` panicked on malformed bytecode).
                    out.push(instrs[k].clone());
                    k += 1;
                    continue;
                };
                // LOAD_CONST(int a) ; LOAD_CONST(int b) ; foldable BINOP
                if k + 2 < instrs.len()
                    && instrs[k + 1].op == OP_LOAD_CONST
                    && is_foldable_binop(instrs[k + 2].op)
                {
                    let Some(v2) = le_i64(&instrs[k + 1].operand) else {
                        out.push(instrs[k].clone());
                        k += 1;
                        continue;
                    };
                    if let Some(folded) = fold_int_binop(instrs[k + 2].op, v, v2) {
                        out.push(Instr {
                            op: OP_LOAD_CONST,
                            operand: folded.to_le_bytes().to_vec(),
                        });
                        k += 3;
                        continue;
                    }
                }
                out.push(instrs[k].clone());
                k += 1;
            } else if op == OP_NEG && k + 1 < instrs.len() && instrs[k + 1].op == OP_NEG {
                // Double negation cancels (identity for all numeric types).
                k += 2;
            } else {
                out.push(instrs[k].clone());
                k += 1;
            }
        }
        *bc = encode_bytecode(&out);
    }
}

/// A single decoded bytecode instruction: an opcode plus its raw operand bytes.
#[derive(Debug, Clone)]
struct Instr {
    op: u8,
    operand: Vec<u8>,
}

/// Read a little-endian `i64` from the first 8 bytes of `bytes`, or `None`
/// if the slice is too short. Replaces the previous
/// `bytes[..8].try_into().unwrap()` which panicked on a truncated operand
/// (micro-debt eradication: a malformed bytecode stream now skips the
/// peephole rule instead of aborting).
fn le_i64(bytes: &[u8]) -> Option<i64> {
    let arr: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(i64::from_le_bytes(arr))
}

/// Read a little-endian `u32` from the first 4 bytes of `bytes`, or `None`
/// if the slice is too short. Companion to [`le_i64`]; the call sites gate
/// on `cnt_bytes.len() == 4`, so this always succeeds on well-formed input,
/// but the explicit `Option` removes the bare `.unwrap()` panic path.
fn le_u32(bytes: &[u8]) -> Option<u32> {
    let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(arr))
}

/// Decode a raw bytecode stream into a sequence of [`Instr`], using the
/// per-opcode operand-width table (including variable-length `CALL`/`SWITCH_INT`
/// /`AGGREGATE` whose inner instructions are decoded recursively). This is the
/// inverse of [`encode_bytecode`].
fn decode_bytecode(bc: &[u8]) -> Vec<Instr> {
    let mut instrs = Vec::new();
    let mut i = 0usize;
    while i < bc.len() {
        let op = bc[i];
        i += 1;
        let (operand, consumed) = decode_operand(bc, i, op);
        i += consumed;
        instrs.push(Instr { op, operand });
    }
    instrs
}

/// Decode the operand bytes for `op` starting at `i`, returning the operand and
/// the number of bytes consumed.
fn decode_operand(bc: &[u8], i: usize, op: u8) -> (Vec<u8>, usize) {
    let take = |n: usize| {
        let end = (i + n).min(bc.len());
        (bc[i..end].to_vec(), end - i)
    };
    match op {
        OP_LOAD_CONST => take(8),
        OP_LOAD_CONST_F64 => take(8),
        OP_LOAD_CONST_STR => take(4),
        OP_LOAD_CONST_I128 | OP_LOAD_CONST_U128 => take(16),
        // T041-PATCHED [BC-5]: `OP_DISCRIMINANT` takes no operand bytes
        // (the emitter pushes it bare). Consuming 4 bytes here made the
        // peephole decoder eat the following `OP_STORE_LOCAL` + its u32
        // local index, so every enum match at O1+ read an uninitialized
        // local. `OP_LEN` still takes a 4-byte operand.
        OP_LOAD_LOCAL | OP_STORE_LOCAL | OP_JUMP | OP_JUMP_IF | OP_LEN => take(4),
        OP_DISCRIMINANT => take(0),
        // The cast operand is two bytes: the cast kind, then the target
        // primitive (`glyim_bytecode_vm::CastTarget`) the cast converts to.
        OP_CAST => take(2),
        OP_ASSERT => {
            // 1-byte expected + 4-byte target.
            let (a, c1) = take(1);
            let (b, c2) = take(4);
            let mut v = a;
            v.extend(b);
            (v, c1 + c2)
        }
        OP_AGGREGATE => {
            // 4-byte count followed by that many inner instructions.
            let (cnt_bytes, _) = take(4);
            let mut v = cnt_bytes.clone();
            let mut consumed = 4;
            if cnt_bytes.len() == 4 {
                let count = le_u32(&cnt_bytes).unwrap_or(0) as usize;
                for _ in 0..count {
                    if i + consumed >= bc.len() {
                        break;
                    }
                    let inner = decode_bytecode(&bc[i + consumed..]);
                    if inner.is_empty() {
                        break;
                    }
                    let used = inner_encoded_len(&inner[0]);
                    v.extend_from_slice(&bc[i + consumed..i + consumed + used]);
                    consumed += used;
                }
            }
            (v, consumed)
        }
        OP_CALL | OP_CALL_INDIRECT => {
            // 4-byte argc, then argc inner instructions, then 4-byte dest + 4 target.
            let (cnt_bytes, _) = take(4);
            let mut v = cnt_bytes.clone();
            let mut consumed = 4;
            if cnt_bytes.len() == 4 {
                let count = le_u32(&cnt_bytes).unwrap_or(0) as usize;
                for _ in 0..count {
                    if i + consumed >= bc.len() {
                        break;
                    }
                    let inner = decode_bytecode(&bc[i + consumed..]);
                    if inner.is_empty() {
                        break;
                    }
                    let used = inner_encoded_len(&inner[0]);
                    v.extend_from_slice(&bc[i + consumed..i + consumed + used]);
                    consumed += used;
                }
                let (rest, c) = take(8); // dest local + target
                v.extend(rest);
                consumed += c;
            }
            (v, consumed)
        }
        OP_SWITCH_INT => {
            // 4-byte count, then count*(8-byte value + 4-byte target), then 4 otherwise.
            let (cnt_bytes, _) = take(4);
            let mut v = cnt_bytes.clone();
            let mut consumed = 4;
            if cnt_bytes.len() == 4 {
                let count = le_u32(&cnt_bytes).unwrap_or(0) as usize;
                for _ in 0..count {
                    let (pair, c) = take(12);
                    v.extend(pair);
                    consumed += c;
                }
                let (otherwise, c) = take(4);
                v.extend(otherwise);
                consumed += c;
            }
            (v, consumed)
        }
        _ => (Vec::new(), 0),
    }
}

/// Encoded length of a single instruction (opcode + operand) so the variable
/// length decoders can advance by exactly one inner instruction.
fn inner_encoded_len(instr: &Instr) -> usize {
    1 + instr.operand.len()
}

/// Encode a sequence of [`Instr`] back into a raw bytecode stream.
fn encode_bytecode(instrs: &[Instr]) -> Vec<u8> {
    let mut bc = Vec::new();
    for instr in instrs {
        bc.push(instr.op);
        bc.extend_from_slice(&instr.operand);
    }
    bc
}

/// Whether an opcode is an integer binary op that can be constant-folded.
fn is_foldable_binop(op: u8) -> bool {
    matches!(
        op,
        OP_ADD
            | OP_SUB
            | OP_MUL
            | OP_DIV
            | OP_REM
            | OP_EQ
            | OP_NE
            | OP_LT
            | OP_GT
            | OP_LE
            | OP_GE
            | OP_AND
            | OP_OR
            | OP_BITAND
            | OP_BITOR
            | OP_BITXOR
            | OP_SHL
            | OP_SHR
    )
}

impl BytecodeBackend {
    fn emit_statement(
        &self,
        bc: &mut Vec<u8>,
        kind: &StatementKind,
        local_tys: &IndexVec<LocalIdx, LocalDecl>,
    ) -> CompResult<()> {
        match kind {
            StatementKind::Assign(place, rvalue) => {
                self.emit_rvalue(bc, rvalue, local_tys)?;
                if place.projection.is_empty() {
                    bc.push(OP_STORE_LOCAL);
                    bc.extend_from_slice(&place.local.to_raw().to_le_bytes());
                } else {
                    self.emit_place_address(bc, place, local_tys)?;
                    bc.push(OP_STORE_FIELD);
                }
                Ok(())
            }
            StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {
                Ok(())
            }
        }
    }

    fn emit_rvalue(
        &self,
        bc: &mut Vec<u8>,
        rvalue: &Rvalue,
        local_tys: &IndexVec<LocalIdx, LocalDecl>,
    ) -> CompResult<()> {
        match rvalue {
            Rvalue::Use(operand) => self.emit_operand(bc, operand, local_tys),
            Rvalue::BinaryOp(op, operands) => {
                self.emit_operand(bc, &operands[0], local_tys)?;
                self.emit_operand(bc, &operands[1], local_tys)?;
                let opcode = match op {
                    BinOp::Add => OP_ADD,
                    BinOp::Sub => OP_SUB,
                    BinOp::Mul => OP_MUL,
                    BinOp::Div => OP_DIV,
                    BinOp::Rem => OP_REM,
                    BinOp::Eq => OP_EQ,
                    BinOp::Ne => OP_NE,
                    BinOp::Lt => OP_LT,
                    BinOp::Gt => OP_GT,
                    BinOp::LtEq => OP_LE,
                    BinOp::GtEq => OP_GE,
                    BinOp::And => OP_AND,
                    BinOp::Or => OP_OR,
                    BinOp::BitAnd => OP_BITAND,
                    BinOp::BitOr => OP_BITOR,
                    BinOp::BitXor => OP_BITXOR,
                    BinOp::Shl => OP_SHL,
                    BinOp::Shr => OP_SHR,
                };
                bc.push(opcode);
                Ok(())
            }
            Rvalue::UnaryOp(op, operand) => {
                self.emit_operand(bc, operand, local_tys)?;
                bc.push(match op {
                    UnOp::Not => OP_NOT,
                    UnOp::Neg => OP_NEG,
                    UnOp::Deref => OP_DEREF,
                });
                Ok(())
            }
            Rvalue::Ref(place, _borrow_kind) => {
                // `&T` and `&mut T` both lower to the same address-taking
                // opcode: in this address-only bytecode model the reference is
                // just a pointer, and mutability is enforced by the
                // borrow-checker (glyim-borrowck), not the codegen backend. The
                // borrow kind is bound (not silently discarded) to document
                // that the distinction lives at the borrow-check layer (plan
                // §20.2).
                self.emit_place_address(bc, place, local_tys)
            }
            Rvalue::Aggregate(_, operands) => {
                bc.push(OP_AGGREGATE);
                bc.extend_from_slice(&(operands.len() as u32).to_le_bytes());
                for o in operands {
                    self.emit_operand(bc, o, local_tys)?;
                }
                Ok(())
            }
            Rvalue::Discriminant(place) => {
                self.emit_operand(bc, &Operand::Copy(place.clone()), local_tys)?;
                bc.push(OP_DISCRIMINANT);
                Ok(())
            }
            Rvalue::Len(place) => {
                // `OP_LEN + u32 local` (RT-4). The previous form emitted a
                // bare `OP_LEN` after loading the operand, which disagreed with
                // the slice-projection site below and desynced the VM stream.
                bc.push(OP_LEN);
                bc.extend_from_slice(&place.local.to_raw().to_le_bytes());
                Ok(())
            }
            Rvalue::Cast(kind, operand, target_ty) => {
                self.emit_operand(bc, operand, local_tys)?;
                bc.push(OP_CAST);
                bc.push(match kind {
                    CastKind::IntToInt => 0,
                    CastKind::FloatToInt => 1,
                    CastKind::IntToFloat => 2,
                    CastKind::PtrToPtr => 3,
                    CastKind::FnPtrToPtr => 4,
                    CastKind::PtrToInt => 5,
                    CastKind::IntToPtr => 6,
                    CastKind::FloatToFloat => 7,
                });
                // The second operand byte names the target primitive, so the
                // VM can implement the cast's real semantics (width-aware
                // integer truncation, int/float conversion) instead of the
                // no-op the single-byte form condemned it to.
                bc.push(self.cast_target_of(*target_ty) as u8);
                Ok(())
            }
            Rvalue::Repeat(operand, mir_const) => {
                bc.push(OP_REPEAT);
                self.emit_operand(bc, operand, local_tys)?;
                self.emit_operand(bc, &Operand::Constant(mir_const.clone()), local_tys)
            }
        }
    }

    fn emit_operand(
        &self,
        bc: &mut Vec<u8>,
        operand: &Operand,
        local_tys: &IndexVec<LocalIdx, LocalDecl>,
    ) -> CompResult<()> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                if place.projection.is_empty() {
                    bc.push(OP_LOAD_LOCAL);
                    bc.extend_from_slice(&place.local.to_raw().to_le_bytes());
                    Ok(())
                } else {
                    self.emit_place_address(bc, place, local_tys)?;
                    bc.push(OP_DEREF);
                    Ok(())
                }
            }
            Operand::Constant(mir_const) => {
                match &mir_const.kind {
                    MirConstKind::Int(v) => match self.wide_int_unsigned(mir_const.ty) {
                        // Wide-typed constant: carry all 128 bits, choosing
                        // the signed/unsigned opcode from the type.
                        Some(true) => {
                            bc.push(OP_LOAD_CONST_U128);
                            bc.extend_from_slice(&(*v as u128).to_le_bytes());
                        }
                        Some(false) => {
                            bc.push(OP_LOAD_CONST_I128);
                            bc.extend_from_slice(&v.to_le_bytes());
                        }
                        None => match i64::try_from(*v) {
                            Ok(n) => {
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&n.to_le_bytes());
                            }
                            Err(_) => {
                                return Err(vec![GlyimDiagnostic::internal_error(
                                    "i128 constant reached bytecode codegen under a \
                                     non-128-bit type: the value does not fit i64 and \
                                     would silently truncate",
                                )]);
                            }
                        },
                    },
                    MirConstKind::Uint(v) => match self.wide_int_unsigned(mir_const.ty) {
                        Some(true) => {
                            bc.push(OP_LOAD_CONST_U128);
                            bc.extend_from_slice(&v.to_le_bytes());
                        }
                        Some(false) => {
                            bc.push(OP_LOAD_CONST_I128);
                            bc.extend_from_slice(&(*v as i128).to_le_bytes());
                        }
                        None => match u64::try_from(*v) {
                            // Narrow unsigned constants keep the historical
                            // 8-byte encoding (the bit pattern in an `Int`).
                            Ok(n) => {
                                bc.push(OP_LOAD_CONST);
                                bc.extend_from_slice(&(n as i64).to_le_bytes());
                            }
                            Err(_) => {
                                return Err(vec![GlyimDiagnostic::internal_error(
                                    "u128 constant reached bytecode codegen under a \
                                     non-128-bit type: the value does not fit u64 and \
                                     would silently truncate",
                                )]);
                            }
                        },
                    },
                    MirConstKind::Bool(b) => {
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&i64::from(*b).to_le_bytes());
                    }
                    MirConstKind::Char(c) => {
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&(*c as i64).to_le_bytes());
                    }
                    MirConstKind::FloatBits(b) => {
                        // A typed constant under its own opcode: raw `f64`
                        // bits, so the VM's float path (IEEE arithmetic,
                        // never integer ops over bit patterns) can see it.
                        bc.push(OP_LOAD_CONST_F64);
                        bc.extend_from_slice(&b.to_le_bytes());
                    }
                    MirConstKind::String(_name) => {
                        // Resolve the interner through the live TyCtx. Hold the
                        // `Arc` in a local so the `&str` we copy out of it
                        // outlives the closure (a bare `.map(|ctx| ...)` would
                        // borrow from a temporary owned by the map closure).
                        let str_content = match self.resolve_ty_ctx() {
                            Some(ctx) => ctx.name_str(*_name).to_string(),
                            None => "string_payload".to_string(),
                        };
                        let idx = self.intern_string(&str_content);
                        bc.push(OP_LOAD_CONST_STR);
                        bc.extend_from_slice(&idx.to_le_bytes());
                    }
                    MirConstKind::Fn(def_id, substs) => {
                        bc.push(OP_LOAD_CONST);
                        let idx = self.intern_fn(*def_id, *substs);
                        bc.extend_from_slice(&i64::from(idx).to_le_bytes());
                    }
                    MirConstKind::ConstRef(def_id, _) => {
                        // T114-PATCHED-BC [LL-19]: emitting the const's
                        // DefId as a "value" made every non-folded const
                        // context push an arbitrary integer instead of the
                        // constant. Reject explicitly rather than silently
                        // miscompile. Const evaluation must fold named
                        // constants into concrete MirConstKind values before
                        // codegen.
                        return Err(vec![GlyimDiagnostic::internal_error(format!(
                            "ConstRef({}) reached bytecode codegen: const \
                             evaluation must fold named constants into \
                             concrete MirConstKind values before codegen.",
                            def_id.to_raw(),
                        ))]);
                    }
                    MirConstKind::Aggregate(elems) => {
                        // Emit each element constant in order; the bytecode
                        // runtime reconstructs the aggregate from the pushed
                        // values (plan §15.3).
                        for e in elems {
                            self.emit_operand(bc, &Operand::Constant(e.clone()), local_tys)?;
                        }
                    }
                    MirConstKind::SizeOf(ty) => {
                        let size = match self.resolve_ty_ctx() {
                            Some(ctx) => {
                                let lc = glyim_layout::SimpleLayoutComputer::new(
                                    &ctx,
                                    glyim_core::primitives::TargetInfo::x86_64(),
                                );
                                lc.layout_of(*ty).map_or(0, |l| l.size.as_u64())
                            }
                            None => 0,
                        };
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&(size as i64).to_le_bytes());
                    }
                    MirConstKind::Unit | MirConstKind::Error => {
                        bc.push(OP_LOAD_CONST);
                        bc.extend_from_slice(&0i64.to_le_bytes());
                    }
                    // Devirtualized by monomorphization before codegen. The
                    // LLVM backend hard-errors on this (lower.rs's
                    // `MirConstKind::VirtualMethod` arm); the bytecode arm
                    // used to silently emit a zero placeholder (P2-B2). Make
                    // it match the LLVM backend's loud rejection.
                    MirConstKind::VirtualMethod { .. } => {
                        return Err(vec![GlyimDiagnostic::internal_error(
                            "internal compiler error: MirConstKind::VirtualMethod \
                             reached bytecode codegen (not devirtualized)"
                                .to_string(),
                        )]);
                    }
                    // PR1: dyn`Trait` dispatch is GAM-only in this PR;
                    // reject cleanly here too (never a silent zero).
                    MirConstKind::VTable { .. } | MirConstKind::DynMethod { .. } => {
                        return Err(vec![GlyimDiagnostic::internal_error(
                            "dyn dispatch not yet supported on bytecode backend (PR2): \
                             MirConstKind::VTable/DynMethod reached bytecode codegen; \
                             compile with the GAM (interp) backend for now"
                                .to_string(),
                        )]);
                    }
                    // P2-B2: `StaticRef` and `Variant` were being silently
                    // lowered to a zero `OP_LOAD_CONST` — every static
                    // reference and every enum-variant constant produced
                    // `0` instead of the address / discriminant the caller
                    // expected. Both LLVM and the const evaluator fold
                    // these to a concrete value before codegen, so reaching
                    // this arm means the folding step was bypassed; the
                    // resulting miscompile was silent. Reject explicitly
                    // (mirroring the `ConstRef` arm above) so the failure
                    // is loud and traceable rather than a wrong value.
                    //
                    // The arm names the exact variant so a future report
                    // says which lowering path needs the missing fold.
                    _ => {
                        return Err(vec![GlyimDiagnostic::internal_error(format!(
                            "mir const kind {:?} reached bytecode codegen: \
                             it must be folded to a concrete MirConstKind \
                             value by const evaluation / lowering before \
                             codegen (P2-B2). The bytecode backend used to \
                             silently emit 0 for this kind.",
                            mir_const.kind
                        ))]);
                    }
                }
                Ok(())
            }
        }
    }

    fn emit_terminator(
        &self,
        bc: &mut Vec<u8>,
        kind: &TerminatorKind,
        local_tys: &IndexVec<LocalIdx, LocalDecl>,
    ) -> CompResult<()> {
        match kind {
            TerminatorKind::Return => {
                // BC-RETURN-FIX: MIR's `Return` means "result is in local 0";
                // the VM's `OP_RETURN` pops the operand stack. Push local 0
                // for value-returning functions. Unit-returning functions
                // push nothing (the VM treats an empty-stack Return as Unit),
                // so their byte layout is unchanged.
                let has_local0 = !local_tys.is_empty();
                let ret_ty = if has_local0 {
                    local_tys[LocalIdx::from_usize(0)].ty
                } else {
                    Ty::UNIT
                };
                if ret_ty != Ty::UNIT {
                    bc.push(OP_LOAD_LOCAL);
                    bc.extend_from_slice(&0u32.to_le_bytes());
                }
                bc.push(OP_RETURN);
                Ok(())
            }
            TerminatorKind::SwitchInt {
                discr,
                switch_ty,
                targets,
            } => {
                if *switch_ty == Ty::BOOL {
                    self.emit_operand(bc, discr, local_tys)?;
                    // Lowering convention (lower_rvalue.rs, builder.rs):
                    // a bool `SwitchInt` is built as
                    // `SwitchTargets::new([(1, then_bb)], else_bb)` — branch
                    // value 1 is the TRUE block, `otherwise` is the FALSE
                    // block. `OP_JUMP_IF` in the VM (`Vm::run`, `Opcode::JumpIf`)
                    // is jump-if-nonzero, i.e. jump-if-true. The previous code
                    // treated the first branch pair as the *false* target and
                    // `otherwise` as the *true* target — the exact opposite —
                    // so every `if` / `while` / match-guard took the wrong arm.
                    let true_target = targets
                        .iter()
                        .find(|(v, _)| *v == 1)
                        .map_or_else(|| targets.otherwise(), |(_, t)| t);
                    let false_target = targets.otherwise();
                    bc.push(OP_JUMP_IF);
                    bc.extend_from_slice(&true_target.to_raw().to_le_bytes());
                    bc.push(OP_JUMP);
                    bc.extend_from_slice(&false_target.to_raw().to_le_bytes());
                } else {
                    self.emit_operand(bc, discr, local_tys)?;
                    bc.push(OP_SWITCH_INT);
                    let count = targets.iter().count() as u32;
                    bc.extend_from_slice(&count.to_le_bytes());
                    for (v, t) in targets.iter() {
                        // T008-PATCHED [BC-1]: `v` from `SwitchTargets::iter`
                        // is `u128`, but the VM's `read_i64` and the peephole
                        // decoder both treat each arm as 8-byte value + 4-byte
                        // target (12 bytes total). Emitting 16 bytes per arm
                        // desynchronised the PC after the first arm so every
                        // enum match landed on a garbage block. The LLVM
                        // backend already truncates to u64 (`val as u64`).
                        bc.extend_from_slice(&(v as u64).to_le_bytes());
                        bc.extend_from_slice(&t.to_raw().to_le_bytes());
                    }
                    bc.extend_from_slice(&targets.otherwise().to_raw().to_le_bytes());
                }
                Ok(())
            }
            TerminatorKind::Goto { target } => {
                bc.push(OP_JUMP);
                bc.extend_from_slice(&target.to_raw().to_le_bytes());
                Ok(())
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let is_indirect = matches!(func, Operand::Copy(_) | Operand::Move(_));
                self.emit_operand(bc, func, local_tys)?;
                for arg in args {
                    match arg {
                        Operand::Copy(_) | Operand::Move(_) => {
                            // Bytecode backend is a stack machine; always pass by value if possible
                            self.emit_operand(bc, arg, local_tys)?;
                        }
                        _ => self.emit_operand(bc, arg, local_tys)?,
                    }
                }
                bc.push(if is_indirect {
                    OP_CALL_INDIRECT
                } else {
                    OP_CALL
                });
                bc.extend_from_slice(&(args.len() as u32).to_le_bytes());
                bc.extend_from_slice(&destination.local.to_raw().to_le_bytes());
                let t = target.unwrap_or_else(|| BasicBlockIdx::from_usize(u32::MAX as usize));
                bc.extend_from_slice(&t.to_raw().to_le_bytes());
                Ok(())
            }
            TerminatorKind::Unreachable => {
                bc.push(OP_TRAP);
                Ok(())
            }
            TerminatorKind::Assert {
                cond,
                expected,
                target,
                ..
            } => {
                self.emit_operand(bc, cond, local_tys)?;
                bc.push(OP_ASSERT);
                bc.push(u8::from(*expected));
                bc.extend_from_slice(&target.to_raw().to_le_bytes());
                Ok(())
            }
            TerminatorKind::Drop { place, target, .. } => {
                self.emit_place_address(bc, place, local_tys)?;
                bc.push(OP_DROP);
                bc.push(OP_JUMP);
                bc.extend_from_slice(&target.to_raw().to_le_bytes());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests;

pub mod vtable;
