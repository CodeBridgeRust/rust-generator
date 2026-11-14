//! C statement → Rust IR statement mapping.

use super::expr::Expr;
use super::meta::IrNodeMeta;

/// A Rust wrapper for statements with diagnostics metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stmt {
    /// Diagnostics metadata (span + original AST kind).
    pub meta: IrNodeMeta,
    /// The statement itself.
    pub stmt: IrStmt,
}

/// All C statement forms mapped to Rust IR.
///
/// Control flow maps directly: `if` → `if`, `while` → `while`, etc.
/// C has no `let` statements — variable declarations become `Stmt::Decl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrStmt {
    /// `{ ... }` — compound statement / block.
    Compound {
        /// The statements inside the block.
        body: Vec<Stmt>,
    },

    /// `if (cond) then [else else]` — if / else-if / else.
    ///
    /// `elif` chains are represented as nested `if` inside `else`.
    If {
        condition: Expr,
        then_branch: Vec<Stmt>,
        else_branch: Option<Vec<Stmt>>,
    },

    /// `while (cond) body` — pre-test loop.
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },

    /// `do body while (cond);` — post-test loop.
    DoWhile {
        body: Vec<Stmt>,
        condition: Expr,
    },

    /// `for (init; cond; inc) body` — for loop.
    For {
        /// Optional initializer (may be `None` for C11+ label-less loops).
        init: Option<Box<Stmt>>,
        /// Loop condition (empty → infinite loop).
        condition: Option<Expr>,
        /// Increment / step expression.
        increment: Option<Expr>,
        /// Loop body.
        body: Vec<Stmt>,
    },

    /// `switch (expr) { cases... }` — switch statement.
    Switch {
        /// The controlling expression.
        condition: Expr,
        /// The compound body (contains case/default labels).
        body: Vec<Stmt>,
    },

    /// `case value:` — case label inside a switch.
    Case {
        /// The case value (integer literal or expression).
        value: Expr,
        /// Statements belonging to this case.
        body: Vec<Stmt>,
    },

    /// `default:` — default label inside a switch.
    Default {
        /// Statements belonging to the default label.
        body: Vec<Stmt>,
    },

    /// `return [expr];` — return statement.
    Return {
        /// `None` → bare `return;` (void return).
        value: Option<Expr>,
    },

    /// `break;` — break out of enclosing loop/switch.
    Break,

    /// `continue;` — skip to next iteration.
    Continue,

    /// `goto label;` — unconditional jump.
    Goto {
        /// The target label name.
        label: String,
    },

    /// `label:` — a label that `goto` can target.
    Label {
        /// The label name.
        label: String,
        /// The statement the label points to.
        body: Box<Stmt>,
    },

    /// `expr;` — a bare expression statement.
    Expression(Expr),
}
