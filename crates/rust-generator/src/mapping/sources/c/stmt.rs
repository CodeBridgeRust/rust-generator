//! C statement AST nodes → `IrStmt` lowering (ТЗ §13, `docs/codegen-map.md` §3.6).
//!
//! Covers `CompoundStatement`, `IfStatement`, `WhileStatement`,
//! `DoWhileStatement`, `ForStatement`, `ReturnStatement`, `BreakStatement`,
//! `ContinueStatement`, `ExpressionStatement` and `NullStatement`. Switch /
//! goto / labels are lowered in their dedicated later tasks.
//!
//! ## Hard constraints enforced here (task hand-off)
//!
//! - **C truthiness.** Every `if` / `while` / `for` condition and the
//!   `do-while` exit are wrapped in `IrExpr::Truthy(x)`, which the emitter
//!   renders as `(x) != 0`. Lowering never lets a C scalar become a Rust
//!   `bool` implicitly (constraint #3, `docs/codegen-map.md` §3.6).
//! - **`DoWhileStatement` → `Loop` + trailing `If { !Truthy(cond) → [Break] }`.**
//!   Rust has no post-test loop, so the exit test lives inside the `loop`
//!   body — the IR carries no dedicated `do-while` node (constraint #1).
//! - **`ForStatement` canonicalisation.** A `for (v = <const>; v < <expr>; v++)`
//!   lowers to `ForRange { var: v, from, to }` → `for v in from..to { … }`.
//!   Every other `for` lowers to `Compound { init; While { Truthy(cond), body +
//!   step } }` — the initialiser is scoped inside a block (constraint #2).
//!
//! ## AST layout assumptions (schema v1.0)
//!
//! The schema fixes `kind ↔ data` but not child order; statements use the
//! conventional orders from `parser-algorithm.md` §4.1:
//! - `IfStatement`: `[cond, then, else?]`
//! - `WhileStatement`: `[cond, body]`
//! - `DoWhileStatement`: `[body, cond]`
//! - `ForStatement`: `[init?, cond?, step?, body]` (body is the final child)
//! - `ReturnStatement`: `[expr?]`
//!
//! A statement child that is a `CompoundStatement` is *spliced* into the
//! enclosing control-flow body (the emitter supplies the braces), while a bare
//! `CompoundStatement` in statement position becomes `IrStmt::Compound`.

use crate::ast::{NodeData, NodeKind};
use crate::diagnostics::W_UNSUPPORTED_CONSTRUCT;
use crate::error::Severity;
use crate::mapping::ir::expr::IrExpr;
use crate::mapping::ir::stmt::IrStmt;
use crate::mapping::ir::{Expr, Stmt};

use super::types::TypeCtx;

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Lower the `CompoundStatement` at `idx` into a flat list of statements.
/// Each child is lowered independently; unsupported children are skipped after
/// recording a diagnostic.
pub(crate) fn lower_block(ctx: &mut TypeCtx<'_>, idx: usize) -> Vec<Stmt> {
    let mut out = Vec::new();
    for child in ctx.child_indices(idx) {
        if let Some(stmt) = lower_stmt(ctx, child) {
            out.push(stmt);
        }
    }
    out
}

/// Lower the body of a control-flow construct. A `CompoundStatement` body is
/// spliced into the returned list (the emitter's own braces stand in for it);
/// any other single statement becomes a one-element list.
fn lower_body(ctx: &mut TypeCtx<'_>, idx: usize) -> Vec<Stmt> {
    if ctx.node_kind(idx) == NodeKind::CompoundStatement {
        lower_block(ctx, idx)
    } else {
        match lower_stmt(ctx, idx) {
            Some(stmt) => vec![stmt],
            None => Vec::new(),
        }
    }
}

/// Lower a single statement node to an `IrStmt`, or `None` when it is a
/// no-op (`NullStatement`) or an unsupported / later-task construct (after
/// pushing the matching diagnostic).
pub(crate) fn lower_stmt(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Stmt> {
    let meta = ctx.meta(idx);
    let stmt = match ctx.node_kind(idx) {
        NodeKind::CompoundStatement => IrStmt::Compound {
            body: lower_block(ctx, idx),
        },

        NodeKind::IfStatement => {
            let kids = ctx.child_indices(idx);
            if kids.len() < 2 {
                return unsupported(ctx, idx, "if statement has no condition/body");
            }
            IrStmt::If {
                condition: truthy(ctx, kids[0]),
                then_branch: lower_body(ctx, kids[1]),
                else_branch: kids.get(2).map(|&e| lower_body(ctx, e)),
            }
        }

        NodeKind::WhileStatement => {
            let kids = ctx.child_indices(idx);
            if kids.len() < 2 {
                return unsupported(ctx, idx, "while statement has no condition/body");
            }
            IrStmt::While {
                condition: truthy(ctx, kids[0]),
                body: lower_body(ctx, kids[1]),
            }
        }

        NodeKind::DoWhileStatement => {
            let kids = ctx.child_indices(idx);
            if kids.len() < 2 {
                return unsupported(ctx, idx, "do-while statement has no body/condition");
            }
            let (body_idx, cond_idx) = (kids[0], kids[1]);
            lower_do_while(ctx, idx, body_idx, cond_idx)
        }

        NodeKind::ForStatement => return lower_for(ctx, idx),

        NodeKind::ReturnStatement => {
            let value = ctx
                .child_indices(idx)
                .first()
                .and_then(|&c| lower_expr(ctx, c));
            IrStmt::Return { value }
        }

        NodeKind::BreakStatement => IrStmt::Break,
        NodeKind::ContinueStatement => IrStmt::Continue,

        NodeKind::ExpressionStatement => {
            let expr = ctx
                .child_indices(idx)
                .first()
                .and_then(|&c| lower_expr(ctx, c))?;
            IrStmt::Expression(expr)
        }

        NodeKind::NullStatement => return None,

        other => {
            return unsupported(
                ctx,
                idx,
                &format!("statement {other:?} is lowered in a later task"),
            );
        }
    };

    Some(Stmt { meta, stmt })
}

// ---------------------------------------------------------------------------
// Do-while → `Loop` + trailing `If { !Truthy(cond) → [Break] }`
// ---------------------------------------------------------------------------

fn lower_do_while(
    ctx: &mut TypeCtx<'_>,
    idx: usize,
    body_idx: usize,
    cond_idx: usize,
) -> IrStmt {
    // Exit test: `if !( (cond) != 0 ) { break; }`, appended after the body so
    // the loop runs its body at least once (C post-test semantics).
    let exit = Stmt {
        meta: ctx.meta(cond_idx),
        stmt: IrStmt::If {
            condition: not_truthy(ctx, cond_idx),
            then_branch: vec![Stmt {
                meta: ctx.meta(cond_idx),
                stmt: IrStmt::Break,
            }],
            else_branch: None,
        },
    };

    let mut body = lower_body(ctx, body_idx);
    body.push(exit);

    let _ = idx; // the loop's own meta lives on the enclosing Stmt
    IrStmt::Loop { body }
}

// ---------------------------------------------------------------------------
// For → canonical `ForRange` or `Compound { init; While { … } }`
// ---------------------------------------------------------------------------

fn lower_for(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Stmt> {
    let meta = ctx.meta(idx);
    let kids = ctx.child_indices(idx);

    // The body is the final child when it is a statement; the remaining
    // children form the `for` header (`init`, `cond`, `step`).
    let (header, body_idx): (Vec<usize>, Option<usize>) = match kids.last().copied() {
        Some(last) if is_stmt_kind(ctx.node_kind(last)) => {
            (kids[..kids.len() - 1].to_vec(), Some(last))
        }
        _ => (kids.clone(), None),
    };

    if header.len() == 3 {
        if let Some(range) = try_canonical_for(ctx, idx, header[0], header[1], header[2], body_idx)
        {
            return Some(range);
        }
    }

    // General `for` → `Compound { init; While { Truthy(cond), body + step } }`.
    let (init_c, cond_c, step_c) = match header.len() {
        0 => (None, None, None),
        1 => (None, Some(header[0]), None),
        2 => (Some(header[0]), Some(header[1]), None),
        _ => (
            Some(header[0]),
            Some(header[1]),
            Some(header[2]),
        ),
    };

    let mut while_body = match body_idx {
        Some(b) => lower_body(ctx, b),
        None => Vec::new(),
    };
    if let Some(step) = step_c {
        if let Some(expr) = lower_expr(ctx, step) {
            while_body.push(Stmt {
                meta: ctx.meta(step),
                stmt: IrStmt::Expression(expr),
            });
        }
    }

    let loop_stmt = match cond_c {
        Some(cond) => Stmt {
            meta: ctx.meta(cond),
            stmt: IrStmt::While {
                condition: truthy(ctx, cond),
                body: while_body,
            },
        },
        None => Stmt {
            meta: meta.clone(),
            stmt: IrStmt::Loop { body: while_body },
        },
    };

    let stmt = match init_c {
        Some(init) => match lower_stmt_or_expr(ctx, init) {
            Some(init_stmt) => IrStmt::Compound {
                body: vec![init_stmt, loop_stmt],
            },
            None => loop_stmt.stmt,
        },
        None => loop_stmt.stmt,
    };

    Some(Stmt { meta, stmt })
}

/// Attempt the canonical `for (v = <const>; v < <to>; v++)` pattern. Returns a
/// `ForRange` statement when init, condition and step all agree on the same
/// loop variable and match the canonical template; otherwise `None`.
fn try_canonical_for(
    ctx: &mut TypeCtx<'_>,
    idx: usize,
    init_c: usize,
    cond_c: usize,
    step_c: usize,
    body_idx: Option<usize>,
) -> Option<Stmt> {
    let (var, from) = canonical_init(ctx, init_c)?;

    // Condition must be `var < <expr>`.
    if ctx.node_kind(cond_c) != NodeKind::BinaryExpr {
        return None;
    }
    let op = match ctx.node_data(cond_c) {
        Some(NodeData::BinaryExpr { op }) => op.clone(),
        _ => return None,
    };
    if op != "<" {
        return None;
    }
    let cond_kids = ctx.child_indices(cond_c);
    if cond_kids.len() != 2 {
        return None;
    }
    if expr_var_name(ctx, cond_kids[0]).as_deref() != Some(var.as_str()) {
        return None;
    }
    let to = lower_expr(ctx, cond_kids[1])?;

    // Step must increment the same variable.
    if !is_incr_of(ctx, step_c, &var) {
        return None;
    }

    let body = match body_idx {
        Some(b) => lower_body(ctx, b),
        None => Vec::new(),
    };

    Some(Stmt {
        meta: ctx.meta(idx),
        stmt: IrStmt::ForRange { var, from, to, body },
    })
}

/// Resolve the canonical init into `(loop_var, from_expr)`. Accepts both an
/// assignment `v = <const>` (optionally wrapped in an `ExpressionStatement`)
/// and a declaration `int v = <const>` whose initialiser is a literal.
fn canonical_init(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<(String, Expr)> {
    let idx = unwrap_expression_statement(ctx, idx);

    if ctx.node_kind(idx) == NodeKind::VariableDeclaration {
        let name = match ctx.node_data(idx) {
            Some(NodeData::VariableDecl { name, .. }) if !name.is_empty() => name.clone(),
            _ => return None,
        };
        let value = ctx
            .child_indices(idx)
            .into_iter()
            .find(|&c| ctx.node_kind(c) == NodeKind::IntegerLiteral)?;
        let from = lower_expr(ctx, value)?;
        return Some((name, from));
    }

    if ctx.node_kind(idx) == NodeKind::AssignmentExpr {
        let op = match ctx.node_data(idx) {
            Some(NodeData::AssignmentExpr { op }) => op.clone(),
            _ => return None,
        };
        if op != "=" {
            return None;
        }
        let kids = ctx.child_indices(idx);
        if kids.len() != 2 {
            return None;
        }
        let var = expr_var_name(ctx, kids[0])?;
        if ctx.node_kind(kids[1]) != NodeKind::IntegerLiteral {
            return None;
        }
        let from = lower_expr(ctx, kids[1])?;
        return Some((var, from));
    }

    None
}

/// A `for`-step is canonical when it increments the loop variable: a `v++` /
/// `++v` unary on `v`, or a `v += <expr>` assignment to `v`.
fn is_incr_of(ctx: &mut TypeCtx<'_>, idx: usize, var: &str) -> bool {
    let idx = unwrap_expression_statement(ctx, idx);
    match ctx.node_kind(idx) {
        NodeKind::UnaryExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::UnaryExpr { op, .. }) => op.clone(),
                _ => return false,
            };
            if op != "++" {
                return false;
            }
            matches!(
                ctx.child_indices(idx).first(),
                Some(&c) if expr_var_name(ctx, c).as_deref() == Some(var)
            )
        }
        NodeKind::AssignmentExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::AssignmentExpr { op }) => op.clone(),
                _ => return false,
            };
            if op != "+=" {
                return false;
            }
            matches!(
                ctx.child_indices(idx).first(),
                Some(&c) if expr_var_name(ctx, c).as_deref() == Some(var)
            )
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Condition truthiness
// ---------------------------------------------------------------------------

/// Wrap the expression at `idx` in `Truthy` (C `x` → `(x) != 0` in Rust).
/// When the operand is unsupported a `Truthy(0)` stub stands in for it — the
/// matching diagnostic is already recorded by `lower_expr`.
fn truthy(ctx: &mut TypeCtx<'_>, idx: usize) -> Expr {
    let meta = ctx.meta(idx);
    let operand = match lower_expr(ctx, idx) {
        Some(e) => e,
        None => Expr {
            meta: meta.clone(),
            expr: IrExpr::IntegerLiteral {
                value: "0".to_string(),
                suffix: None,
            },
        },
    };
    Expr {
        meta,
        expr: IrExpr::Truthy {
            operand: Box::new(operand),
        },
    }
}

/// `!Truthy(x)` — the `do-while` exit test.
fn not_truthy(ctx: &mut TypeCtx<'_>, idx: usize) -> Expr {
    let meta = ctx.meta(idx);
    let operand = truthy(ctx, idx);
    Expr {
        meta,
        expr: IrExpr::UnaryExpr {
            op: "!".to_string(),
            operand: Box::new(operand),
        },
    }
}

// ---------------------------------------------------------------------------
// Expression lowering (subset required by the statement constructs)
// ---------------------------------------------------------------------------

/// Lower an expression node. Only the forms a statement header / condition can
/// carry are translated here; everything else becomes `W_UNSUPPORTED_CONSTRUCT`
/// and is lowered by the dedicated expression task.
fn lower_expr(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Expr> {
    let meta = ctx.meta(idx);
    let expr = match ctx.node_kind(idx) {
        NodeKind::Identifier => match ctx.node_data(idx) {
            Some(NodeData::Identifier { name }) => IrExpr::Identifier { name: name.clone() },
            _ => return unsupported_expr(ctx, idx, "identifier has no name"),
        },
        NodeKind::IntegerLiteral => match ctx.node_data(idx) {
            Some(NodeData::IntegerLiteral { value, suffix }) => IrExpr::IntegerLiteral {
                value: value.clone(),
                suffix: suffix.clone(),
            },
            _ => return unsupported_expr(ctx, idx, "integer literal has no value"),
        },
        NodeKind::FloatLiteral => match ctx.node_data(idx) {
            Some(NodeData::FloatLiteral { value, suffix }) => IrExpr::FloatLiteral {
                value: value.clone(),
                suffix: suffix.clone(),
            },
            _ => return unsupported_expr(ctx, idx, "float literal has no value"),
        },
        NodeKind::ParenExpr => {
            // Transparent wrapper: lower the single operand (parenthesised
            // grouping is recovered by the emitter from IR precedence).
            return match ctx.child_indices(idx).first() {
                Some(&c) => lower_expr(ctx, c),
                None => unsupported_expr(ctx, idx, "parenthesised expression is empty"),
            };
        }
        NodeKind::BinaryExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::BinaryExpr { op }) => op.clone(),
                _ => return unsupported_expr(ctx, idx, "binary expression has no operator"),
            };
            let kids = ctx.child_indices(idx);
            if kids.len() != 2 {
                return unsupported_expr(ctx, idx, "binary expression needs two operands");
            }
            let left = Box::new(lower_expr(ctx, kids[0])?);
            let right = Box::new(lower_expr(ctx, kids[1])?);
            IrExpr::BinaryExpr { op, left, right }
        }
        NodeKind::UnaryExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::UnaryExpr { op, .. }) => op.clone(),
                _ => return unsupported_expr(ctx, idx, "unary expression has no operator"),
            };
            let kids = ctx.child_indices(idx);
            if kids.len() != 1 {
                return unsupported_expr(ctx, idx, "unary expression needs one operand");
            }
            let operand = Box::new(lower_expr(ctx, kids[0])?);
            IrExpr::UnaryExpr { op, operand }
        }
        NodeKind::AssignmentExpr => {
            let op = match ctx.node_data(idx) {
                Some(NodeData::AssignmentExpr { op }) => op.clone(),
                _ => return unsupported_expr(ctx, idx, "assignment has no operator"),
            };
            let kids = ctx.child_indices(idx);
            if kids.len() != 2 {
                return unsupported_expr(ctx, idx, "assignment needs left and right operands");
            }
            let left = Box::new(lower_expr(ctx, kids[0])?);
            let right = Box::new(lower_expr(ctx, kids[1])?);
            IrExpr::AssignmentExpr { op, left, right }
        }
        other => {
            return unsupported_expr(
                ctx,
                idx,
                &format!("expression {other:?} is lowered in a later task"),
            );
        }
    };

    Some(Expr { meta, expr })
}

// ---------------------------------------------------------------------------
// Small shared helpers
// ---------------------------------------------------------------------------

/// Whether `idx` names the identifier `var` (through any `ParenExpr` wrapper).
fn expr_var_name(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<String> {
    match ctx.node_kind(idx) {
        NodeKind::Identifier => match ctx.node_data(idx) {
            Some(NodeData::Identifier { name }) if !name.is_empty() => Some(name.clone()),
            _ => None,
        },
        NodeKind::ParenExpr => ctx
            .child_indices(idx)
            .first()
            .and_then(|&c| expr_var_name(ctx, c)),
        _ => None,
    }
}

/// Peel a transparent `ExpressionStatement` wrapper, exposing its inner
/// expression / declaration node used by the canonical `for` detection.
fn unwrap_expression_statement(ctx: &mut TypeCtx<'_>, idx: usize) -> usize {
    if ctx.node_kind(idx) == NodeKind::ExpressionStatement {
        if let Some(&c) = ctx.child_indices(idx).first() {
            return c;
        }
    }
    idx
}

/// Lower a `for`-init that may itself be a statement (declaration / expression
/// statement) or a bare expression (wrapped as `IrStmt::Expression`).
fn lower_stmt_or_expr(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Stmt> {
    if is_stmt_kind(ctx.node_kind(idx)) {
        lower_stmt(ctx, idx)
    } else {
        let meta = ctx.meta(idx);
        let expr = lower_expr(ctx, idx)?;
        Some(Stmt {
            meta,
            stmt: IrStmt::Expression(expr),
        })
    }
}

/// Statement `kind`s — used to identify a `for` body child (the final statement)
/// from the expression-only header.
fn is_stmt_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CompoundStatement
            | NodeKind::IfStatement
            | NodeKind::WhileStatement
            | NodeKind::DoWhileStatement
            | NodeKind::ForStatement
            | NodeKind::SwitchStatement
            | NodeKind::CaseStatement
            | NodeKind::DefaultStatement
            | NodeKind::ReturnStatement
            | NodeKind::BreakStatement
            | NodeKind::ContinueStatement
            | NodeKind::GotoStatement
            | NodeKind::LabelStatement
            | NodeKind::ExpressionStatement
            | NodeKind::NullStatement
    )
}

/// Record a `W_UNSUPPORTED_CONSTRUCT` diagnostic and yield `None` so the caller
/// drops the construct.
fn unsupported(ctx: &mut TypeCtx<'_>, idx: usize, message: &str) -> Option<Stmt> {
    ctx.push_diag(Severity::Warning, W_UNSUPPORTED_CONSTRUCT, message.to_string(), idx);
    None
}

/// Expression-context twin of [`unsupported`].
fn unsupported_expr(ctx: &mut TypeCtx<'_>, idx: usize, message: &str) -> Option<Expr> {
    ctx.push_diag(Severity::Warning, W_UNSUPPORTED_CONSTRUCT, message.to_string(), idx);
    None
}
