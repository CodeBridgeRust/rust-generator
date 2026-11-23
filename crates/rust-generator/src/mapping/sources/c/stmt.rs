//! C statement AST nodes → `IrStmt` lowering (ТЗ §13, `docs/codegen-map.md` §3.6).
//!
//! Covers `CompoundStatement`, `IfStatement`, `WhileStatement`,
//! `DoWhileStatement`, `ForStatement`, `ReturnStatement`, `BreakStatement`,
//! `ContinueStatement`, `ExpressionStatement`, `NullStatement`,
//! `SwitchStatement` + `CaseStatement` + `DefaultStatement`, `GotoStatement`
//! and `LabelStatement`.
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
//! - **`SwitchStatement`: `match` only without fallthrough.** With fallthrough
//!   the switch lowers to `let mut __sw = …; 'sw: loop { if __sw == C { … };
//!   … break 'sw; }` plus `I_SWITCH_FALLTHROUGH_TRANSLATED` — a nested `match`
//!   **cannot** express C fallthrough and is forbidden (task hand-off,
//!   ТЗ §13.12).
//! - **`goto` state machine lives inside `IrFn.body`.** `let mut __state: u32`
//!   and `loop { match __state { … } }` are generated as *function-body*
//!   statements (lowering rewrites the body statement list), never as
//!   module-level items, so every call owns its own state. Jumps crossing the
//!   function body's top-level block boundaries keep the
//!   `W_UNSUPPORTED_CONSTRUCT` fallback (ТЗ §13.13).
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

use std::collections::HashMap;

use crate::ast::{NodeData, NodeKind};
use crate::diagnostics::{
    I_GOTO_TRANSLATED_STATE_MACHINE, I_SWITCH_FALLTHROUGH_TRANSLATED, W_UNSUPPORTED_CONSTRUCT,
};
use crate::error::Severity;
use crate::mapping::ir::expr::IrExpr;
use crate::mapping::ir::stmt::IrStmt;
use crate::mapping::ir::{Expr, IrNodeMeta, IrType, IrUIntKind, MatchArm, MatchPattern, Stmt};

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

        NodeKind::SwitchStatement => return lower_switch(ctx, idx),

        NodeKind::GotoStatement => {
            let label_idx = match ctx.child_indices(idx).first().copied() {
                Some(c) => c,
                None => return unsupported(ctx, idx, "goto statement has no target label"),
            };
            let label = match ctx.node_data(label_idx) {
                Some(NodeData::Identifier { name }) if !name.is_empty() => name.clone(),
                _ => return unsupported(ctx, idx, "goto target is not an identifier"),
            };
            IrStmt::Goto { label }
        }

        NodeKind::LabelStatement => {
            let kids = ctx.child_indices(idx);
            if kids.len() < 2 {
                return unsupported(ctx, idx, "label statement has no labelled statement");
            }
            let label = match ctx.node_data(kids[0]) {
                Some(NodeData::Identifier { name }) if !name.is_empty() => name.clone(),
                _ => return unsupported(ctx, idx, "label name is not an identifier"),
            };
            let body = match kids.get(1).and_then(|&c| lower_stmt(ctx, c)) {
                Some(stmt) => Box::new(stmt),
                // An unsupported / empty labelled statement keeps the label
                // position so the state-machine region split stays correct.
                None => Box::new(Stmt {
                    meta: ctx.meta(idx),
                    stmt: IrStmt::Compound { body: Vec::new() },
                }),
            };
            IrStmt::Label { label, body }
        }

        NodeKind::CaseStatement | NodeKind::DefaultStatement => {
            return unsupported(ctx, idx, "case / default outside a switch statement");
        }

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

fn lower_do_while(ctx: &mut TypeCtx<'_>, idx: usize, body_idx: usize, cond_idx: usize) -> IrStmt {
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
        _ => (Some(header[0]), Some(header[1]), Some(header[2])),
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
        stmt: IrStmt::ForRange {
            var,
            from,
            to,
            body,
        },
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
// Switch → `Match` (no fallthrough) or `'sw: loop` chain (fallthrough)
// ---------------------------------------------------------------------------

/// Loop label / control variable reserved by the fallthrough lowering
/// (`docs/codegen-map.md` §3.6: names are lowering-owned).
const SWITCH_LABEL: &str = "sw";
const SWITCH_VAR: &str = "__sw";

/// A `case` / `default` unit collected from a switch body.
struct CaseUnit {
    /// `case` control-expression child index (`None` for `default:`).
    value: Option<usize>,
    /// `true` when the case carried more than one value expression
    /// (`case a ... b:` GNU range) — unsupported in the MVP.
    range: bool,
    /// AST indices of the statements owned by this unit, in source order.
    stmts: Vec<usize>,
}

/// Lower `switch (expr) { case ... }` (ТЗ §13.12).
///
/// No fallthrough → `IrStmt::Match` (`case` → arm pattern, `default:` → `_`,
/// `switch`-level `break` elided). With fallthrough → the labeled-loop chain
/// (`let mut __sw = expr; 'sw: loop { if __sw == C { … }; break 'sw; }`); a
/// nested `match` is forbidden there because it cannot express fallthrough.
fn lower_switch(ctx: &mut TypeCtx<'_>, idx: usize) -> Option<Stmt> {
    let meta = ctx.meta(idx);
    let kids = ctx.child_indices(idx);

    // The controlling expression is the first non-statement child.
    let ctrl_idx = match kids
        .iter()
        .copied()
        .find(|&c| !is_stmt_kind(ctx.node_kind(c)))
    {
        Some(c) => c,
        None => return unsupported(ctx, idx, "switch statement has no controlling expression"),
    };
    let ctrl = lower_expr(ctx, ctrl_idx)?;

    let mut units: Vec<CaseUnit> = Vec::new();
    collect_case_units(ctx, &kids, ctrl_idx, &mut units);

    if units.iter().any(|u| u.range) {
        return unsupported(ctx, idx, "case ranges (`case a ... b:`) are not supported");
    }
    if units.is_empty() {
        // `switch (x) { }` — keep the (possibly side-effecting) control expr.
        return Some(Stmt {
            meta: meta.clone(),
            stmt: IrStmt::Compound {
                body: vec![Stmt {
                    meta: ctrl.meta.clone(),
                    stmt: IrStmt::Expression(ctrl),
                }],
            },
        });
    }

    let lowered: Vec<(Option<Expr>, Vec<Stmt>)> = units
        .iter()
        .map(|unit| {
            let value = match unit.value {
                Some(v) => Some(lower_expr(ctx, v)?),
                None => None,
            };
            let mut body = Vec::new();
            for &stmt_idx in &unit.stmts {
                body.extend(lower_body(ctx, stmt_idx));
            }
            Some((value, body))
        })
        .collect::<Option<Vec<_>>>()?;

    if lowered
        .iter()
        .any(|(_, body)| body.iter().any(|s| matches!(s.stmt, IrStmt::Goto { .. })))
    {
        ctx.push_diag(
            Severity::Warning,
            W_UNSUPPORTED_CONSTRUCT,
            "goto inside a switch body is emitted as a jump comment; switch semantics approximate"
                .to_string(),
            idx,
        );
    }

    // Fallthrough heuristic (docs/codegen-map.md §3.6): a non-final unit whose
    // body does not end with `break` / `return` / `goto` / `continue` reaches
    // the next unit.
    let fallthrough = lowered[..lowered.len() - 1]
        .iter()
        .any(|(_, body)| !body_ends_diverging(body));

    let stmt = if fallthrough {
        lower_switch_fallthrough(ctx, idx, &meta, ctrl, lowered)
    } else {
        lower_switch_match(ctrl, lowered)
    };

    Some(Stmt { meta, stmt })
}

/// Walk switch-body children, grouping statements into `case` / `default`
/// units. A `CompoundStatement` child (the conventional switch body) is
/// flattened recursively; statements before the first label are unreachable
/// in C and dropped.
fn collect_case_units(
    ctx: &TypeCtx<'_>,
    kids: &[usize],
    ctrl_idx: usize,
    units: &mut Vec<CaseUnit>,
) {
    for &idx in kids {
        if idx == ctrl_idx {
            continue;
        }
        match ctx.node_kind(idx) {
            NodeKind::CaseStatement => {
                let unit_kids = ctx.child_indices(idx);
                let values: Vec<usize> = unit_kids
                    .iter()
                    .copied()
                    .filter(|&c| !is_stmt_kind(ctx.node_kind(c)))
                    .collect();
                units.push(CaseUnit {
                    value: values.first().copied(),
                    range: values.len() > 1,
                    stmts: unit_kids
                        .iter()
                        .copied()
                        .filter(|&c| is_stmt_kind(ctx.node_kind(c)))
                        .collect(),
                });
            }
            NodeKind::DefaultStatement => units.push(CaseUnit {
                value: None,
                range: false,
                stmts: ctx.child_indices(idx),
            }),
            NodeKind::CompoundStatement => {
                collect_case_units(ctx, &ctx.child_indices(idx), ctrl_idx, units)
            }
            other if is_stmt_kind(other.clone()) => {
                if let Some(unit) = units.last_mut() {
                    unit.stmts.push(idx);
                }
            }
            _ => {}
        }
    }
}

/// No-fallthrough shape: `match expr { C => { … } _ => { … } }`.
fn lower_switch_match(ctrl: Expr, units: Vec<(Option<Expr>, Vec<Stmt>)>) -> IrStmt {
    let mut arms: Vec<MatchArm> = Vec::new();
    let mut default: Option<MatchArm> = None;

    for (value, mut body) in units {
        // A C `break` leaves the switch; in a Rust `match` arm the block end
        // already does that, so switch-level breaks are elided.
        strip_switch_breaks(&mut body);
        let pattern = match value {
            Some(Expr {
                expr: IrExpr::IntegerLiteral { value, .. },
                ..
            }) => MatchPattern::Literal { value },
            Some(expr) => MatchPattern::Const { expr },
            None => MatchPattern::Default,
        };
        let arm = MatchArm { pattern, body };
        if matches!(arm.pattern, MatchPattern::Default) {
            default = Some(arm);
        } else {
            arms.push(arm);
        }
    }
    // `_` must stay last: a literal arm after it would trip
    // `unreachable_patterns` under `rustc -D warnings`.
    if let Some(arm) = default {
        arms.push(arm);
    }

    IrStmt::Match {
        scrutinee: ctrl,
        arms,
    }
}

/// Fallthrough shape (hard constraint #1):
/// `let mut __sw = expr; 'sw: loop { if __sw == C { … } … break 'sw; }`.
///
/// A unit that falls through re-arms `__sw` with the next literal case value
/// so the following guard fires; the loop guarantees single-pass termination.
/// C `break` (leaves the switch) becomes `break 'sw;` and a switch-level C
/// `continue` (exits the switch into the enclosing loop) becomes `break 'sw;`
/// too — execution resumes after the machine, which is exactly the C effect.
fn lower_switch_fallthrough(
    ctx: &mut TypeCtx<'_>,
    idx: usize,
    meta: &IrNodeMeta,
    ctrl: Expr,
    units: Vec<(Option<Expr>, Vec<Stmt>)>,
) -> IrStmt {
    ctx.push_diag(
        Severity::Info,
        I_SWITCH_FALLTHROUGH_TRANSLATED,
        format!("switch with fallthrough translated to `'{SWITCH_LABEL}: loop` chain"),
        idx,
    );

    let values: Vec<Option<Expr>> = units.iter().map(|(value, _)| value.clone()).collect();
    let count = units.len();

    let mut chain: Vec<Stmt> = Vec::with_capacity(count + 1);
    let mut reassigned = false;

    for (i, (_value, mut body)) in units.into_iter().enumerate() {
        label_breaks_to(&mut body, SWITCH_LABEL);
        truncate_after_diverges(&mut body);

        let falls_through = i + 1 < count && !body_ends_diverging(&body);
        if falls_through {
            if let Some(target) = values[i + 1].clone() {
                reassigned = true;
                body.push(Stmt {
                    meta: meta.clone(),
                    stmt: IrStmt::Expression(Expr {
                        meta: meta.clone(),
                        expr: IrExpr::AssignmentExpr {
                            op: "=".to_string(),
                            left: Box::new(ident_expr(meta, SWITCH_VAR)),
                            right: Box::new(target),
                        },
                    }),
                });
            }
        }

        let condition = match _value {
            Some(v) => Expr {
                meta: meta.clone(),
                expr: IrExpr::BinaryExpr {
                    op: "==".to_string(),
                    left: Box::new(ident_expr(meta, SWITCH_VAR)),
                    right: Box::new(v),
                },
            },
            // `default:` in the chain runs when no case guard matched or a
            // preceding unit fell through into it. (A `default:` placed
            // before a *matching* literal case in a fallthrough switch is a
            // documented MVP approximation.)
            None => Expr {
                meta: meta.clone(),
                expr: IrExpr::Truthy {
                    operand: Box::new(Expr {
                        meta: meta.clone(),
                        expr: IrExpr::IntegerLiteral {
                            value: "1".to_string(),
                            suffix: None,
                        },
                    }),
                },
            },
        };

        chain.push(Stmt {
            meta: meta.clone(),
            stmt: IrStmt::If {
                condition,
                then_branch: body,
                else_branch: None,
            },
        });
    }

    chain.push(Stmt {
        meta: meta.clone(),
        stmt: IrStmt::BreakTo {
            label: SWITCH_LABEL.to_string(),
        },
    });

    IrStmt::Compound {
        body: vec![
            Stmt {
                meta: meta.clone(),
                stmt: IrStmt::Let {
                    name: SWITCH_VAR.to_string(),
                    mutable: reassigned,
                    ty: None,
                    init: Some(ctrl),
                },
            },
            Stmt {
                meta: meta.clone(),
                stmt: IrStmt::LoopLabeled {
                    label: SWITCH_LABEL.to_string(),
                    body: chain,
                },
            },
        ],
    }
}

/// Elide `switch`-level `break`s: drop them at unit level and inside plain
/// (non-loop) nesting; breaks owned by nested loops are kept.
fn strip_switch_breaks(stmts: &mut Vec<Stmt>) {
    stmts.retain(|s| !matches!(s.stmt, IrStmt::Break));
    for stmt in stmts.iter_mut() {
        match &mut stmt.stmt {
            IrStmt::Compound { body } => strip_switch_breaks(body),
            IrStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                strip_switch_breaks(then_branch);
                if let Some(alt) = else_branch {
                    strip_switch_breaks(alt);
                }
            }
            _ => {}
        }
    }
}

/// Rewrite switch-level `break` / `continue` into `break 'label;` for the
/// fallthrough loop (nested-loop breaks are the loops' own).
fn label_breaks_to(stmts: &mut [Stmt], label: &str) {
    for stmt in stmts.iter_mut() {
        match &mut stmt.stmt {
            IrStmt::Break | IrStmt::Continue => {
                stmt.stmt = IrStmt::BreakTo {
                    label: label.to_string(),
                };
            }
            IrStmt::Compound { body } => label_breaks_to(body, label),
            IrStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                label_breaks_to(then_branch, label);
                if let Some(alt) = else_branch {
                    label_breaks_to(alt, label);
                }
            }
            _ => {}
        }
    }
}

/// Whether a statement diverges (ends the switch body's linear flow).
fn is_diverging(stmt: &Stmt) -> bool {
    matches!(
        stmt.stmt,
        IrStmt::Break
            | IrStmt::BreakTo { .. }
            | IrStmt::Continue
            | IrStmt::Return { .. }
            | IrStmt::Goto { .. }
    )
}

/// Whether a unit body ends with a diverging statement.
fn body_ends_diverging(body: &[Stmt]) -> bool {
    body.last().is_some_and(is_diverging)
}

/// Drop statements after the first top-level diverging one: they are already
/// dead in C, and keeping them behind `break 'sw;` would make them
/// unreachable code in Rust.
fn truncate_after_diverges(stmts: &mut Vec<Stmt>) {
    if let Some(pos) = stmts.iter().position(is_diverging) {
        stmts.truncate(pos + 1);
    }
}

// ---------------------------------------------------------------------------
// goto / labels → function-local `__state` state machine (ТЗ §13.13)
// ---------------------------------------------------------------------------

/// State variable reserved by the goto lowering (`docs/codegen-map.md` §3.6).
const STATE_VAR: &str = "__state";

/// Rewrite a function body that uses `goto` / labels into the machine
/// `let mut __state: u32 = 0; loop { match __state { … } }` — emitted as
/// **`IrFn.body` statements**, never at module level, so every call owns its
/// state (recursion / threads safe).
///
/// Labels with no `goto` are unwrapped (no-op). Jumps nested below the body
/// top level (crossing block boundaries) or targeting an unknown label keep
/// the `// goto …` fallback after a `W_UNSUPPORTED_CONSTRUCT`.
pub(crate) fn lower_gotos_in_body(ctx: &mut TypeCtx<'_>, body: &mut Vec<Stmt>, fn_idx: usize) {
    // Region split: region 0 is the code before the first label; each label
    // starts a region and gets its state id.
    let mut regions: Vec<Vec<Stmt>> = vec![Vec::new()];
    let mut label_state: HashMap<String, usize> = HashMap::new();
    for stmt in body.drain(..) {
        match stmt.stmt {
            IrStmt::Label { label, body } => {
                label_state.entry(label).or_insert(regions.len());
                regions.push(Vec::new());
                regions.last_mut().unwrap().push(*body);
            }
            _ => regions.last_mut().unwrap().push(stmt),
        }
    }

    let goto_count = regions
        .iter()
        .flatten()
        .filter(|s| matches!(s.stmt, IrStmt::Goto { .. }))
        .count();

    // Hard constraint #3: a jump below the body top level crosses blocks.
    let nested_jumps = regions
        .iter()
        .flatten()
        .filter(|s| !matches!(s.stmt, IrStmt::Goto { .. }))
        .filter(|s| deep_has_jump(s))
        .count();

    if goto_count == 0 && nested_jumps == 0 {
        // Labels without any goto have no meaning in Rust: unwrap to no-op.
        *body = regions.into_iter().flatten().collect();
        return;
    }

    if nested_jumps > 0 {
        ctx.push_diag(
            Severity::Warning,
            W_UNSUPPORTED_CONSTRUCT,
            "goto / label crossing block boundaries is not translated; jump kept as comment"
                .to_string(),
            fn_idx,
        );
        *body = regions.into_iter().flatten().collect();
        return;
    }

    for stmt in regions.iter().flatten() {
        if let IrStmt::Goto { label } = &stmt.stmt {
            if !label_state.contains_key(label) {
                ctx.push_diag(
                    Severity::Warning,
                    W_UNSUPPORTED_CONSTRUCT,
                    format!("goto target '{label}' is not a label in this function body"),
                    fn_idx,
                );
                *body = regions.into_iter().flatten().collect();
                return;
            }
        }
    }

    let meta = ctx.meta(fn_idx);
    let last_region = regions.len() - 1;
    let mut arms: Vec<MatchArm> = Vec::with_capacity(regions.len() + 1);

    for (region_id, region) in regions.into_iter().enumerate() {
        let mut arm_body: Vec<Stmt> = Vec::new();
        let mut jumped_to: Option<usize> = None;

        for stmt in region {
            // A `goto` dominates the rest of its region — the statements
            // after it are unreachable in C as well.
            if let IrStmt::Goto { label } = &stmt.stmt {
                jumped_to = label_state.get(label).copied();
                break;
            }
            arm_body.push(stmt);
        }

        match jumped_to {
            Some(target) => {
                arm_body.push(state_assign(&meta, target));
                arm_body.push(Stmt {
                    meta: meta.clone(),
                    stmt: IrStmt::Continue,
                });
            }
            None if !arm_body.last().is_some_and(is_diverging) => {
                // Fall through to the next region, or leave the machine.
                if region_id < last_region {
                    arm_body.push(state_assign(&meta, region_id + 1));
                } else {
                    arm_body.push(Stmt {
                        meta: meta.clone(),
                        stmt: IrStmt::Break,
                    });
                }
            }
            None => {}
        }

        arms.push(MatchArm {
            pattern: MatchPattern::Literal {
                value: region_id.to_string(),
            },
            body: arm_body,
        });
    }

    arms.push(MatchArm {
        pattern: MatchPattern::Default,
        body: vec![Stmt {
            meta: meta.clone(),
            stmt: IrStmt::Break,
        }],
    });

    // `__state` + `loop` are body-local statements — never module items.
    *body = vec![
        Stmt {
            meta: meta.clone(),
            stmt: IrStmt::Let {
                name: STATE_VAR.to_string(),
                mutable: true,
                ty: Some(IrType::UInt(IrUIntKind::UInt)),
                init: Some(Expr {
                    meta: meta.clone(),
                    expr: IrExpr::IntegerLiteral {
                        value: "0".to_string(),
                        suffix: None,
                    },
                }),
            },
        },
        Stmt {
            meta: meta.clone(),
            stmt: IrStmt::Loop {
                body: vec![Stmt {
                    meta: meta.clone(),
                    stmt: IrStmt::Match {
                        scrutinee: ident_expr(&meta, STATE_VAR),
                        arms,
                    },
                }],
            },
        },
    ];

    ctx.push_diag(
        Severity::Info,
        I_GOTO_TRANSLATED_STATE_MACHINE,
        "goto / labels translated to a function-local __state machine".to_string(),
        fn_idx,
    );
}

/// Whether a statement subtree (below body top level) still carries a
/// `goto` / label that the region split cannot reach.
fn deep_has_jump(stmt: &Stmt) -> bool {
    match &stmt.stmt {
        IrStmt::Goto { .. } | IrStmt::Label { .. } => true,
        IrStmt::Compound { body } => body.iter().any(deep_has_jump),
        IrStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            then_branch.iter().any(deep_has_jump)
                || else_branch
                    .as_deref()
                    .is_some_and(|alt| alt.iter().any(deep_has_jump))
        }
        IrStmt::While { body, .. }
        | IrStmt::Loop { body }
        | IrStmt::LoopLabeled { body, .. }
        | IrStmt::Switch { body, .. }
        | IrStmt::Case { body, .. }
        | IrStmt::Default { body } => body.iter().any(deep_has_jump),
        IrStmt::ForRange { body, .. } => body.iter().any(deep_has_jump),
        IrStmt::Match { arms, .. } => arms.iter().any(|arm| arm.body.iter().any(deep_has_jump)),
        _ => false,
    }
}

/// `__state = <value>` as an expression statement helper.
fn state_assign(meta: &IrNodeMeta, value: usize) -> Stmt {
    Stmt {
        meta: meta.clone(),
        stmt: IrStmt::Expression(Expr {
            meta: meta.clone(),
            expr: IrExpr::AssignmentExpr {
                op: "=".to_string(),
                left: Box::new(ident_expr(meta, STATE_VAR)),
                right: Box::new(Expr {
                    meta: meta.clone(),
                    expr: IrExpr::IntegerLiteral {
                        value: value.to_string(),
                        suffix: None,
                    },
                }),
            },
        }),
    }
}

/// An identifier expression for a lowering-reserved name.
fn ident_expr(meta: &IrNodeMeta, name: &str) -> Expr {
    Expr {
        meta: meta.clone(),
        expr: IrExpr::Identifier {
            name: name.to_string(),
        },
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
    ctx.push_diag(
        Severity::Warning,
        W_UNSUPPORTED_CONSTRUCT,
        message.to_string(),
        idx,
    );
    None
}

/// Expression-context twin of [`unsupported`].
fn unsupported_expr(ctx: &mut TypeCtx<'_>, idx: usize, message: &str) -> Option<Expr> {
    ctx.push_diag(
        Severity::Warning,
        W_UNSUPPORTED_CONSTRUCT,
        message.to_string(),
        idx,
    );
    None
}
