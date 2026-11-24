//! C expression AST nodes → `IrExpr` lowering (ТЗ §13.7, `docs/codegen-map.md` §3.7–§3.8).
//!
//! Covers `Identifier`, `IntegerLiteral`, `FloatLiteral`, `BinaryExpr`,
//! `UnaryExpr` and `AssignmentExpr`; `ParenExpr` is a transparent wrapper.
//! The remaining expression kinds (`CallExpr`, `MemberExpr`, `IndexExpr`,
//! `CastExpr`, `TernaryExpr`, `SizeofExpr`, string / char literals) stay
//! `W_UNSUPPORTED_CONSTRUCT` until their dedicated tasks.
//!
//! ## Hard constraints enforced here (task hand-off)
//!
//! - **Keyword identifiers.** A C identifier that is a Rust keyword
//!   (`match`, `type`, …) is renamed at lowering time with the configured
//!   `naming.keyword_suffix` (`match` → `match_`) and carries an
//!   `I_KEYWORD_RENAMED` **info** diagnostic (constraint #1,
//!   `docs/codegen-map.md` §3.7). The emitter's own sanitizer is idempotent
//!   over the renamed form.
//! - **Signed-overflow warning.** `+`, `-`, `*` whose operands are not proven
//!   unsigned / float / pointer raise `W_SEMANTIC_LOSS_SIGNED_OVERFLOW`
//!   (warning) whenever `behavior.overflow_strategy == RustDefault`
//!   (constraint #2): C signed overflow is UB, Rust's is a panic (debug) or
//!   wrap (release) — the semantics diverge. `Wrapping` / `Checked` strategies
//!   emulate C and suppress the warning.
//! - **Deref is its own IR node.** `*p` lowers to `IrExpr::Deref(p)` — never
//!   a plain `UnaryExpr` — so the emitter can localise `unsafe` around it:
//!   `unsafe { (*p) }` (constraint #3, ТЗ §13.10 / codegen-map §3.7).
//! - **Increment / decrement.** In value position the postfix form becomes
//!   the block `{ let __t = x; x += 1; __t }` and the prefix form
//!   `{ x += 1; x }` (`IrExpr::Block`, constraint #3) — C's side effect plus
//!   old / new value, expressible in Rust only as a statement block. In
//!   statement position (value discarded: `ExpressionStatement`, `for`-step)
//!   the plain in-place form `x += 1` / `x -= 1` is used.
//!
//! ## Signedness heuristic (MVP, no full type analysis)
//!
//! Operand classes come from literals (`u`/`U` suffix → unsigned, otherwise
//! signed for integers; float literals are floats) and from `TypeCtx::var_types`
//! (file-scope variables and function parameters registered by `items.rs`).
//! An unknown identifier is assumed signed — the C default — so the warning
//! stays conservative on the safe side rather than silently dropping UB.

use crate::ast::{NodeData, NodeKind};
use crate::config::OverflowStrategy;
use crate::diagnostics::{
    I_KEYWORD_RENAMED, W_SEMANTIC_LOSS_SIGNED_OVERFLOW, W_UNSUPPORTED_CONSTRUCT,
};
use crate::emitter::keywords::is_rust_keyword;
use crate::error::Severity;
use crate::mapping::ir::expr::IrExpr;
use crate::mapping::ir::stmt::IrStmt;
use crate::mapping::ir::{Expr, IrNodeMeta, IrType, Stmt};

use super::types::TypeCtx;

/// Lowering-owned temporary name for the postfix increment block
/// (`{ let __t = x; x += 1; __t }`). The `__` prefix is the reserved
/// lowering namespace (`docs/codegen-map.md` §3.6).
const INCREMENT_TEMP: &str = "__t";

/// C binary operators that translate 1:1 into Rust (`docs/codegen-map.md`
/// §3.7 `BinaryExpr` — identity mapping).
const BINARY_OPS: &[&str] = &[
    "+", "-", "*", "/", "%", "<<", ">>", "&", "|", "^", "==", "!=", "<", ">", "<=", ">=", "&&",
    "||",
];

/// Compound and plain assignment operators (`docs/codegen-map.md` §3.7
/// `AssignmentExpr`).
const ASSIGN_OPS: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", "&=", "|=", "^=",
];

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Lower the expression at `idx` in **value position** (its result is used).
pub(crate) fn lower_expression(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Expr> {
    let meta = ctx.meta(idx);
    let expr = match ctx.node_kind(idx) {
        NodeKind::Identifier => {
            let name = match ctx.node_data(idx) {
                Some(NodeData::Identifier { name }) if !name.is_empty() => name.clone(),
                _ => return unsupported(ctx, idx, "identifier has no name"),
            };
            lower_identifier(ctx, idx, &name)
        }

        NodeKind::IntegerLiteral => match ctx.node_data(idx) {
            Some(NodeData::IntegerLiteral { value, suffix }) => IrExpr::IntegerLiteral {
                value: value.clone(),
                suffix: suffix.clone(),
            },
            _ => return unsupported(ctx, idx, "integer literal has no value"),
        },

        NodeKind::FloatLiteral => {
            let (value, suffix) = match ctx.node_data(idx) {
                Some(NodeData::FloatLiteral { value, suffix }) => (value.clone(), suffix.clone()),
                _ => return unsupported(ctx, idx, "float literal has no value"),
            };
            if matches!(suffix.as_deref(), Some(s) if s.ends_with('l') || s.ends_with('L')) {
                // `long double` has no Rust counterpart: emit the literal as
                // `f64` and flag the precision loss (codegen-map §3.8).
                ctx.push_diag(
                    Severity::Warning,
                    W_UNSUPPORTED_CONSTRUCT,
                    "long-double float literal lowered as f64 (no Rust `long double`)".to_string(),
                    idx,
                );
            }
            IrExpr::FloatLiteral { value, suffix }
        }

        NodeKind::ParenExpr => {
            // Transparent wrapper: grouping is recovered by the emitter.
            return match ctx.child_indices(idx).first() {
                Some(&c) => lower_expression(ctx, c),
                None => unsupported(ctx, idx, "parenthesised expression is empty"),
            };
        }

        NodeKind::BinaryExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::BinaryExpr { op }) => op.clone(),
                _ => return unsupported(ctx, idx, "binary expression has no operator"),
            };
            if !BINARY_OPS.contains(&op.as_str()) {
                return unsupported(ctx, idx, &format!("binary operator '{op}' has no Rust mapping"));
            }
            let kids = ctx.child_indices(idx);
            if kids.len() != 2 {
                return unsupported(ctx, idx, "binary expression needs two operands");
            }
            let left = Box::new(lower_expression(ctx, kids[0])?);
            let right = Box::new(lower_expression(ctx, kids[1])?);
            check_signed_overflow(ctx, idx, &op, kids[0], kids[1]);
            IrExpr::BinaryExpr { op, left, right }
        }

        NodeKind::UnaryExpr => {
            let (op, prefix) = match ctx.node_data(idx) {
                Some(NodeData::UnaryExpr { op, prefix }) => (op.clone(), *prefix),
                _ => return unsupported(ctx, idx, "unary expression has no operator"),
            };
            let kids = ctx.child_indices(idx);
            if kids.len() != 1 {
                return unsupported(ctx, idx, "unary expression needs one operand");
            }
            match op.as_str() {
                // Constraint #3: dereference is a dedicated IR node so the
                // emitter wraps it in a localised `unsafe` block.
                "*" if prefix => IrExpr::Deref {
                    operand: Box::new(lower_expression(ctx, kids[0])?),
                },
                "++" | "--" => return lower_increment(ctx, idx, kids[0], &op, prefix),
                "+" | "-" | "!" | "~" | "&" => IrExpr::UnaryExpr {
                    op,
                    operand: Box::new(lower_expression(ctx, kids[0])?),
                },
                other => {
                    return unsupported(ctx, idx, &format!("unary operator '{other}' is unsupported"))
                }
            }
        }

        NodeKind::AssignmentExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::AssignmentExpr { op }) => op.clone(),
                _ => return unsupported(ctx, idx, "assignment has no operator"),
            };
            if !ASSIGN_OPS.contains(&op.as_str()) {
                return unsupported(ctx, idx, &format!("assignment operator '{op}' is unsupported"));
            }
            let kids = ctx.child_indices(idx);
            if kids.len() != 2 {
                return unsupported(ctx, idx, "assignment needs left and right operands");
            }
            let left = Box::new(lower_expression(ctx, kids[0])?);
            let right = Box::new(lower_expression(ctx, kids[1])?);
            IrExpr::AssignmentExpr { op, left, right }
        }

        other => {
            return unsupported(
                ctx,
                idx,
                &format!("expression {other:?} is lowered in a later task"),
            );
        }
    };

    Some(Expr { meta, expr })
}

/// Lower the expression at `idx` in **statement position** — its value is
/// discarded (`ExpressionStatement`, `for`-step). Postfix / prefix `++` / `--`
/// collapse to the in-place `x += 1` / `x -= 1` form instead of the
/// value-position temp block.
pub(crate) fn lower_expression_statement(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Expr> {
    let idx = unwrap_statement_expr(ctx, idx);
    let meta = ctx.meta(idx);

    if ctx.node_kind(idx) == NodeKind::UnaryExpr {
        let op = match ctx.node_data(idx) {
            Some(NodeData::UnaryExpr { op, .. }) => op.clone(),
            _ => String::new(),
        };
        if matches!(op.as_str(), "++" | "--") {
            let kids = ctx.child_indices(idx);
            if kids.len() != 1 {
                return unsupported(ctx, idx, "unary expression needs one operand");
            }
            return Some(increment_assignment(
                &meta,
                lower_expression(ctx, kids[0])?,
                &op,
            ));
        }
    }

    lower_expression(ctx, idx)
}

// ---------------------------------------------------------------------------
// Identifier
// ---------------------------------------------------------------------------

/// Lower an identifier reference, renaming Rust keywords with the configured
/// suffix and recording the mandated info diagnostic (constraint #1).
fn lower_identifier(ctx: &mut TypeCtx<'_>, idx: usize, name: &str) -> IrExpr {
    if is_rust_keyword(name) {
        let renamed = format!("{name}{}", ctx.config.naming.keyword_suffix);
        ctx.push_diag(
            Severity::Info,
            I_KEYWORD_RENAMED,
            format!("C identifier '{name}' renamed to '{renamed}' (Rust keyword)"),
            idx,
        );
        return IrExpr::Identifier { name: renamed };
    }
    IrExpr::Identifier {
        name: name.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Increment / decrement
// ---------------------------------------------------------------------------

/// Value-position `x++` / `++x` / `x--` / `--x` as a Rust block:
/// postfix → `{ let __t = x; x op= 1; __t }`, prefix → `{ x op= 1; x }`
/// (constraint #3 — the C side effect and old / new value both survive).
fn lower_increment(
    ctx: &mut TypeCtx<'_>,
    idx: usize,
    operand_idx: usize,
    op: &str,
    prefix: bool,
) -> Option<Expr> {
    let meta = ctx.meta(idx);
    let operand = lower_expression(ctx, operand_idx)?;

    let update = increment_assignment(&meta, operand.clone(), op);
    let update_stmt = Stmt {
        meta: meta.clone(),
        stmt: IrStmt::Expression(update),
    };

    let stmts = if prefix {
        vec![update_stmt, tail_expr(operand)]
    } else {
        vec![
            Stmt {
                meta: meta.clone(),
                stmt: IrStmt::Let {
                    name: INCREMENT_TEMP.to_string(),
                    mutable: false,
                    ty: None,
                    init: Some(operand.clone()),
                },
            },
            update_stmt,
            tail_expr(ident_expr(&meta, INCREMENT_TEMP)),
        ]
    };

    Some(Expr {
        meta,
        expr: IrExpr::Block { stmts },
    })
}

/// The in-place twin: `x += 1` / `x -= 1` as a value-less assignment.
fn increment_assignment(meta: &IrNodeMeta, operand: Expr, op: &str) -> Expr {
    let assign_op = if op == "++" { "+=" } else { "-=" };
    Expr {
        meta: meta.clone(),
        expr: IrExpr::AssignmentExpr {
            op: assign_op.to_string(),
            left: Box::new(operand),
            right: Box::new(Expr {
                meta: meta.clone(),
                expr: IrExpr::IntegerLiteral {
                    value: "1".to_string(),
                    suffix: None,
                },
            }),
        },
    }
}

/// An expression wrapped as the tail of an `IrExpr::Block`.
fn tail_expr(expr: Expr) -> Stmt {
    Stmt {
        meta: expr.meta.clone(),
        stmt: IrStmt::Expression(expr),
    }
}

fn ident_expr(meta: &IrNodeMeta, name: &str) -> Expr {
    Expr {
        meta: meta.clone(),
        expr: IrExpr::Identifier {
            name: name.to_string(),
        },
    }
}

// ---------------------------------------------------------------------------
// Signed-overflow detection
// ---------------------------------------------------------------------------

/// The C operand class the lowering can attribute to an expression subtree.
enum OperandClass {
    Signed,
    Unsigned,
    /// Float operand — signed-integer overflow semantics do not apply.
    Float,
    /// Pointer operand — `add`/`offset` lowering is a later task.
    Pointer,
    /// Type unknown; an identifier is treated as the C default (signed) only
    /// through [`OperandClass::assumed_signed`].
    Unknown,
}

impl OperandClass {
    /// Types that rule the signed-integer overflow warning out.
    fn excludes_overflow_warning(&self) -> bool {
        matches!(self, Self::Unsigned | Self::Float | Self::Pointer)
    }
}

/// Constraint #2: `+`, `-`, `*` over operands that are not proven unsigned /
/// float / pointer warn under the `RustDefault` overflow strategy.
fn check_signed_overflow(ctx: &mut TypeCtx<'_>, idx: usize, op: &str, left: usize, right: usize) {
    if !matches!(op, "+" | "-" | "*") {
        return;
    }
    if !matches!(ctx.config.behavior.overflow_strategy, OverflowStrategy::RustDefault) {
        return;
    }
    if operand_class(ctx, left).excludes_overflow_warning()
        || operand_class(ctx, right).excludes_overflow_warning()
    {
        return;
    }
    ctx.push_diag(
        Severity::Warning,
        W_SEMANTIC_LOSS_SIGNED_OVERFLOW,
        format!(
            "`{op}` over signed operands: C signed overflow is UB, Rust panics (debug) or wraps (release)"
        ),
        idx,
    );
}

/// Classify the expression subtree at `idx` (best effort — unknown is
/// permitted and treated as signed by the warning gate).
fn operand_class(ctx: &TypeCtx<'_>, idx: usize) -> OperandClass {
    match ctx.node_kind(idx) {
        NodeKind::ParenExpr => ctx
            .child_indices(idx)
            .first()
            .map_or(OperandClass::Unknown, |&c| operand_class(ctx, c)),
        NodeKind::IntegerLiteral => match ctx.node_data(idx) {
            Some(NodeData::IntegerLiteral { suffix, .. }) => {
                if suffix
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains('u'))
                {
                    OperandClass::Unsigned
                } else {
                    OperandClass::Signed
                }
            }
            _ => OperandClass::Unknown,
        },
        NodeKind::FloatLiteral => OperandClass::Float,
        NodeKind::Identifier => match ctx.node_data(idx) {
            Some(NodeData::Identifier { name }) => match ctx.var_types.get(name) {
                Some(IrType::Int(_)) | Some(IrType::Char) => OperandClass::Signed,
                Some(IrType::UInt(_)) => OperandClass::Unsigned,
                Some(IrType::Float(_)) => OperandClass::Float,
                Some(IrType::Pointer(..)) => OperandClass::Pointer,
                _ => OperandClass::Unknown,
            },
            _ => OperandClass::Unknown,
        },
        NodeKind::AssignmentExpr => ctx
            .child_indices(idx)
            .first()
            .map_or(OperandClass::Unknown, |&c| operand_class(ctx, c)),
        NodeKind::UnaryExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::UnaryExpr { op, .. }) => op.clone(),
                _ => return OperandClass::Unknown,
            };
            match op.as_str() {
                "&" => OperandClass::Pointer,
                "*" => OperandClass::Unknown, // pointee type unresolvable without full analysis
                _ => ctx
                    .child_indices(idx)
                    .first()
                    .map_or(OperandClass::Unknown, |&c| operand_class(ctx, c)),
            }
        }
        _ => OperandClass::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Small shared helpers
// ---------------------------------------------------------------------------

/// Peel a transparent `ExpressionStatement` / `ParenExpr` wrapper so the
/// statement-position entry point reaches the inner expression node.
fn unwrap_statement_expr(ctx: &mut TypeCtx<'_>, idx: usize) -> usize {
    if matches!(
        ctx.node_kind(idx),
        NodeKind::ExpressionStatement | NodeKind::ParenExpr
    ) {
        if let Some(&c) = ctx.child_indices(idx).first() {
            return unwrap_statement_expr(ctx, c);
        }
    }
    idx
}

/// Record a `W_UNSUPPORTED_CONSTRUCT` diagnostic and yield `None`.
fn unsupported(ctx: &mut TypeCtx<'_>, idx: usize, message: &str) -> Option<Expr> {
    ctx.push_diag(
        Severity::Warning,
        W_UNSUPPORTED_CONSTRUCT,
        message.to_string(),
        idx,
    );
    None
}
