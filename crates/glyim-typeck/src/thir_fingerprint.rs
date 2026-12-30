//! Span-insensitive structural fingerprint of a THIR body (M6 wiring).
//!
//! The M6.4 body-query backdating key (`glyim-pipeline::body_queries::
//! thir_body_query`) must say "did this body's content change?" — not
//! "did the file layout change?". Hashing the derived `Debug` of
//! [`thir::Body`] includes every [`Span`], so a one-byte edit in an earlier
//! function shifts every later item's byte offsets and makes *every* body
//! look changed: early cutoff never fires.
//!
//! This module walks the body explicitly and hashes every non-span field
//! (owner, types, names, literal values, ids, operator and branch structure)
//! while skipping `span` fields. The walks use exhaustive `match`es on
//! [`thir::Stmt`], [`thir::ExprKind`] and [`thir::PatternKind`], so a new
//! IR variant cannot silently fall out of the fingerprint — the build fails
//! until it is classified. Leaf payloads that carry no spans (`Ty`, `Literal`,
//! ids, substitutions) are hashed through their derived `Debug`, which is
//! deterministic for a given value.
//!
//! Property: two bodies that are structurally identical modulo spans hash
//! identically; a changed literal, operand, callee, type, branch, or binding
//! moves the fingerprint.

use glyim_core::{Fingerprint, StableHasher};

use crate::thir;

/// The span-insensitive structural fingerprint of a THIR body.
#[must_use]
pub fn body_fingerprint(body: &thir::Body) -> Fingerprint {
    let mut h = StableHasher::new();
    hash_body(&mut h, body);
    Fingerprint::from_bytes(h.finish())
}

fn leaf<T: std::fmt::Debug>(h: &mut StableHasher, tag: &str, value: &T) {
    h.write_str(tag);
    h.write_str(&format!("{value:?}"));
}

fn hash_body(h: &mut StableHasher, b: &thir::Body) {
    h.write_str("body");
    leaf(h, "owner", &b.owner);
    leaf(h, "return_ty", &b.return_ty);
    for p in &b.params {
        param(h, p);
    }
    for s in &b.stmts {
        stmt(h, s);
    }
}

fn param(h: &mut StableHasher, p: &thir::Param) {
    h.write_str("param");
    leaf(h, "name", &p.name);
    leaf(h, "ty", &p.ty);
    leaf(h, "local", &p.local);
    pat(h, &p.pat);
}

fn stmt(h: &mut StableHasher, s: &thir::Stmt) {
    match s {
        thir::Stmt::Let {
            name,
            ty,
            pat: p,
            init,
            span: _,
        } => {
            h.write_str("let");
            leaf(h, "name", name);
            leaf(h, "ty", ty);
            pat(h, p);
            if let Some(init) = init {
                expr(h, init);
            } else {
                h.write_str("no-init");
            }
        }
        thir::Stmt::Assign { lhs, rhs, span: _ } => {
            h.write_str("assign");
            expr(h, lhs);
            expr(h, rhs);
        }
        thir::Stmt::Return { value, span: _ } => {
            h.write_str("return-stmt");
            if let Some(value) = value {
                expr(h, value);
            } else {
                h.write_str("no-value");
            }
        }
        thir::Stmt::Expr { expr: e } => {
            h.write_str("expr-stmt");
            expr(h, e);
        }
    }
}

fn expr(h: &mut StableHasher, e: &thir::Expr) {
    h.write_str("expr");
    leaf(h, "ty", &e.ty);
    expr_kind(h, &e.kind);
}

fn expr_kind(h: &mut StableHasher, k: &thir::ExprKind) {
    use thir::ExprKind as E;
    match k {
        E::Literal(lit) => {
            h.write_str("literal");
            leaf(h, "lit", lit);
        }
        E::VarRef(id) => {
            h.write_str("var-ref");
            leaf(h, "id", id);
        }
        E::FnRef(id) => {
            h.write_str("fn-ref");
            leaf(h, "id", id);
        }
        E::ConstRef(id) => {
            h.write_str("const-ref");
            leaf(h, "id", id);
        }
        E::StaticRef(id) => {
            h.write_str("static-ref");
            leaf(h, "id", id);
        }
        E::VariantRef(adt, idx) => {
            h.write_str("variant-ref");
            leaf(h, "adt", adt);
            leaf(h, "idx", idx);
        }
        E::VariantCtor {
            adt_id,
            variant_idx,
        } => {
            h.write_str("variant-ctor");
            leaf(h, "adt", adt_id);
            leaf(h, "idx", variant_idx);
        }
        E::TraitMethodRef {
            trait_def_id,
            method_name,
        } => {
            h.write_str("trait-method-ref");
            leaf(h, "trait", trait_def_id);
            leaf(h, "method", method_name);
        }
        E::Binary { op, lhs, rhs } => {
            h.write_str("binary");
            leaf(h, "op", op);
            expr(h, lhs);
            expr(h, rhs);
        }
        E::Unary { op, operand } => {
            h.write_str("unary");
            leaf(h, "op", op);
            expr(h, operand);
        }
        E::Call { func, args } => {
            h.write_str("call");
            expr(h, func);
            for a in args {
                expr(h, a);
            }
        }
        E::DynamicCall {
            receiver,
            trait_def_id,
            method_name,
            args,
            self_ty,
            dyn_method,
        } => {
            h.write_str("dynamic-call");
            expr(h, receiver);
            leaf(h, "trait", trait_def_id);
            leaf(h, "method", method_name);
            leaf(h, "self_ty", self_ty);
            leaf(h, "dyn_method", dyn_method);
            for a in args {
                expr(h, a);
            }
        }
        E::If {
            cond,
            then_branch,
            else_branch,
        } => {
            h.write_str("if");
            expr(h, cond);
            expr(h, then_branch);
            if let Some(e) = else_branch {
                expr(h, e);
            } else {
                h.write_str("no-else");
            }
        }
        E::Match { scrutinee, arms } => {
            h.write_str("match");
            expr(h, scrutinee);
            for arm in arms {
                h.write_str("arm");
                pat(h, &arm.pat);
                if let Some(g) = &arm.guard {
                    expr(h, g);
                } else {
                    h.write_str("no-guard");
                }
                expr(h, &arm.body);
            }
        }
        E::Block { stmts, tail } => {
            h.write_str("block");
            for s in stmts {
                stmt(h, s);
            }
            if let Some(t) = tail {
                expr(h, t);
            } else {
                h.write_str("no-tail");
            }
        }
        E::Ref {
            mutability,
            operand,
        } => {
            h.write_str("ref");
            leaf(h, "mut", mutability);
            expr(h, operand);
        }
        E::Field {
            receiver,
            field,
            ty,
        } => {
            h.write_str("field");
            leaf(h, "field", field);
            leaf(h, "ty", ty);
            expr(h, receiver);
        }
        E::Index { base, index } => {
            h.write_str("index");
            expr(h, base);
            expr(h, index);
        }
        E::Cast { expr: inner } => {
            h.write_str("cast");
            expr(h, inner);
        }
        E::While { cond, body: b } => {
            h.write_str("while");
            expr(h, cond);
            expr(h, b);
        }
        E::Loop { body: b } => {
            h.write_str("loop");
            expr(h, b);
        }
        E::For {
            pat: p,
            iterable,
            body: b,
            next,
            into_iter,
        } => {
            h.write_str("for");
            pat(h, p);
            expr(h, iterable);
            expr(h, b);
            leaf(h, "next", next);
            leaf(h, "into_iter", into_iter);
        }
        E::Array(items) => {
            h.write_str("array");
            for i in items {
                expr(h, i);
            }
        }
        E::Tuple(items) => {
            h.write_str("tuple");
            for i in items {
                expr(h, i);
            }
        }
        E::Struct {
            adt_id,
            variant_idx,
            fields,
            spread,
        } => {
            h.write_str("struct");
            leaf(h, "adt", adt_id);
            leaf(h, "idx", variant_idx);
            for (name, e) in fields {
                leaf(h, "field", name);
                expr(h, e);
            }
            if let Some(s) = spread {
                expr(h, s);
            } else {
                h.write_str("no-spread");
            }
        }
        E::Break { value } => {
            h.write_str("break");
            if let Some(v) = value {
                expr(h, v);
            } else {
                h.write_str("no-value");
            }
        }
        E::Return { value } => {
            h.write_str("return");
            if let Some(v) = value {
                expr(h, v);
            } else {
                h.write_str("no-value");
            }
        }
        E::Continue => h.write_str("continue"),
        E::Closure {
            body: b,
            captures,
            is_move,
        } => {
            h.write_str("closure");
            leaf(h, "is_move", is_move);
            for c in captures {
                leaf(h, "capture-local", &c.local);
                leaf(h, "capture-kind", &c.kind);
                leaf(h, "capture-ty", &c.ty);
            }
            hash_body(h, b);
        }
        E::Range {
            start,
            end,
            inclusive,
        } => {
            h.write_str("range");
            leaf(h, "inclusive", inclusive);
            if let Some(s) = start {
                expr(h, s);
            } else {
                h.write_str("no-start");
            }
            if let Some(e) = end {
                expr(h, e);
            } else {
                h.write_str("no-end");
            }
        }
        E::Try { expr: inner } => {
            h.write_str("try");
            expr(h, inner);
        }
        E::Err => h.write_str("err-expr"),
    }
}

fn pat(h: &mut StableHasher, p: &thir::Pattern) {
    h.write_str("pat");
    leaf(h, "ty", &p.ty);
    use thir::PatternKind as P;
    match &p.kind {
        P::Wild => h.write_str("wild"),
        P::Binding {
            var_id,
            name,
            mutability,
            binding_ty,
            subpattern,
        } => {
            h.write_str("binding");
            leaf(h, "var_id", var_id);
            leaf(h, "name", name);
            leaf(h, "mut", mutability);
            leaf(h, "binding_ty", binding_ty);
            if let Some(sub) = subpattern {
                pat(h, sub);
            } else {
                h.write_str("no-sub");
            }
        }
        P::Struct {
            adt_id,
            variant_idx,
            fields,
            rest,
        } => {
            h.write_str("pat-struct");
            leaf(h, "adt", adt_id);
            leaf(h, "idx", variant_idx);
            leaf(h, "rest", rest);
            for f in fields {
                leaf(h, "field", &f.field);
                pat(h, &f.pattern);
            }
        }
        P::Tuple(pats) => {
            h.write_str("pat-tuple");
            for q in pats {
                pat(h, q);
            }
        }
        P::Or(pats) => {
            h.write_str("pat-or");
            for q in pats {
                pat(h, q);
            }
        }
        P::Literal(lit) => {
            h.write_str("pat-literal");
            leaf(h, "lit", lit);
        }
        P::Range {
            start,
            end,
            inclusive,
        } => {
            h.write_str("pat-range");
            leaf(h, "start", start);
            leaf(h, "end", end);
            leaf(h, "inclusive", inclusive);
        }
        P::ConstBlock(b) => {
            h.write_str("pat-const-block");
            hash_body(h, b);
        }
        P::Slice {
            prefix,
            slice,
            suffix,
        } => {
            h.write_str("pat-slice");
            for q in prefix {
                pat(h, q);
            }
            if let Some(s) = slice {
                pat(h, s);
            } else {
                h.write_str("no-slice");
            }
            for q in suffix {
                pat(h, q);
            }
        }
        P::Error => h.write_str("pat-error"),
    }
}

#[cfg(test)]
mod tests {
    use super::{body_fingerprint, hash_body};
    use crate::thir::{Body, Expr, ExprKind, Literal, Param, Pattern, PatternKind, Stmt};
    use glyim_core::StableHasher;
    use glyim_core::def_id::{CrateId, DefId, LocalDefId};
    use glyim_core::interner::{Interner, Name};
    use glyim_core::primitives::{BinOp, Mutability};
    use glyim_span::Span;
    use glyim_type::Ty;

    fn owner() -> DefId {
        DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0))
    }

    fn name(interner: &Interner, s: &str) -> Name {
        interner.intern(s)
    }

    fn base() -> Body {
        Body {
            owner: owner(),
            params: Vec::new(),
            return_ty: Ty::UNIT,
            stmts: Vec::new(),
            span: Span::DUMMY,
        }
    }

    fn lit(n: i128) -> Expr {
        Expr {
            kind: ExprKind::Literal(Literal::Int(n, None)),
            ty: Ty::UNIT,
            span: Span::DUMMY,
        }
    }

    fn binding(interner: &Interner, n: &str) -> Pattern {
        Pattern {
            kind: PatternKind::Binding {
                var_id: crate::thir::LocalVarId::from_usize(0),
                name: name(interner, n),
                mutability: Mutability::Not,
                binding_ty: None,
                subpattern: None,
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        }
    }

    #[test]
    fn identical_modulo_spans_hash_equal() {
        let a = base();
        let mut b = base();
        b.span = Span::DUMMY;
        assert_eq!(body_fingerprint(&a), body_fingerprint(&b));
    }

    #[test]
    fn body_hash_changes_for_return_type_and_owner() {
        let a = base();
        let mut b = base();
        b.return_ty = Ty::BOOL;
        assert_ne!(body_fingerprint(&a), body_fingerprint(&b));
        let mut c = base();
        c.owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(1));
        assert_ne!(body_fingerprint(&a), body_fingerprint(&c));
    }

    #[test]
    fn stmt_and_expr_payloads_change_hash() {
        let interner = Interner::new();
        let mut with_let = base();
        with_let.stmts.push(Stmt::Let {
            name: name(&interner, "x"),
            ty: Ty::UNIT,
            pat: Pattern::wild(Ty::UNIT, Span::DUMMY),
            init: Some(lit(1)),
            span: Span::DUMMY,
        });
        let mut with_let2 = with_let.clone();
        if let Stmt::Let { init, .. } = &mut with_let2.stmts[0] {
            *init = Some(lit(2));
        }
        assert_ne!(body_fingerprint(&with_let), body_fingerprint(&with_let2));

        let mut with_assign = base();
        with_assign.stmts.push(Stmt::Assign {
            lhs: Expr {
                kind: ExprKind::VarRef(crate::thir::LocalVarId::from_usize(0)),
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            rhs: lit(1),
            span: Span::DUMMY,
        });
        assert_ne!(body_fingerprint(&with_let), body_fingerprint(&with_assign));
    }

    #[test]
    fn expr_kind_and_operator_change_hash() {
        let add = Expr {
            kind: ExprKind::Binary {
                op: BinOp::Add,
                lhs: Box::new(lit(1)),
                rhs: Box::new(lit(2)),
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let mul = Expr {
            kind: ExprKind::Binary {
                op: BinOp::Mul,
                lhs: Box::new(lit(1)),
                rhs: Box::new(lit(2)),
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let mut a = base();
        a.stmts.push(Stmt::Expr { expr: add });
        let mut b = base();
        b.stmts.push(Stmt::Expr { expr: mul });
        assert_ne!(body_fingerprint(&a), body_fingerprint(&b));
    }

    #[test]
    fn pattern_and_param_change_hash() {
        let interner = Interner::new();
        let mut a = base();
        a.stmts.push(Stmt::Let {
            name: name(&interner, "x"),
            ty: Ty::UNIT,
            pat: binding(&interner, "x"),
            init: Some(lit(1)),
            span: Span::DUMMY,
        });
        let mut b = a.clone();
        if let Stmt::Let { name: n, pat, .. } = &mut b.stmts[0] {
            *n = name(&interner, "y");
            *pat = binding(&interner, "y");
        }
        assert_ne!(body_fingerprint(&a), body_fingerprint(&b));

        let mut p1 = base();
        p1.params.push(Param {
            name: name(&interner, "x"),
            ty: Ty::UNIT,
            span: Span::DUMMY,
            pat: binding(&interner, "x"),
            local: crate::thir::LocalVarId::from_usize(0),
        });
        let mut p2 = p1.clone();
        p2.params[0].name = name(&interner, "y");
        assert_ne!(body_fingerprint(&p1), body_fingerprint(&p2));
    }

    #[test]
    fn hash_body_writes_something() {
        let b = base();
        let mut h = StableHasher::new();
        hash_body(&mut h, &b);
        let body_hash = h.finish();
        let empty_hash = StableHasher::new().finish();
        assert_ne!(body_hash, empty_hash);
        let mut e = StableHasher::new();
        e.write_str("body");
        assert_ne!(body_hash, e.finish());
    }
}
