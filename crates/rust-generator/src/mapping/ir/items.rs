//! C items: functions, typedefs, structs, unions, enums, variables.

use super::expr::Expr;
use super::meta::IrNodeMeta;
use super::stmt::Stmt;
use super::types::Spanned;

/// A Rust wrapper for top-level / scoped items with diagnostics metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Diagnostics metadata (span + original AST kind).
    pub meta: IrNodeMeta,
    /// The item itself.
    pub item: IrItem,
}

/// All C top-level and scoped item forms mapped to Rust IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrItem {
    /// C function definition / declaration.
    ///
    /// `body` is `None` for forward declarations / header-only prototypes.
    Function {
        /// The function name.
        name: String,
        /// The return type (may be `IrType::Void`).
        ret: Spanned,
        /// Parameter declarations (each carries a span for diagnostics).
        params: Vec<Spanned>,
        /// Function body — `None` for declarations / headers.
        body: Option<Vec<Stmt>>,
        /// Storage class / linkage hints: `static`, `inline`, `extern`, etc.
        storage_class: String,
    },

    /// `typedef Name Type;` — type alias.
    Typedef {
        /// The typedef name (what it's called in C).
        name: String,
        /// The type being aliased.
        aliased: Spanned,
    },

    /// `struct Name { fields... }` — struct definition.
    Struct {
        /// The struct name (may be empty for anonymous structs).
        name: Option<String>,
        /// The struct fields.
        fields: Vec<StructField>,
        /// Storage class / qualifiers: `static`, `_Thread_local`, etc.
        storage_class: String,
    },

    /// `union Name { members... }` — union definition.
    Union {
        /// The union name (may be empty for anonymous unions).
        name: Option<String>,
        /// The union members.
        members: Vec<StructField>,
        /// Storage class / qualifiers.
        storage_class: String,
    },

    /// `enum Name { variants... }` — enum definition.
    Enum {
        /// The enum name (may be empty for anonymous enums).
        name: Option<String>,
        /// The underlying integer type (may be `None` — compiler decides).
        underlying_type: Option<Spanned>,
        /// The enum variants.
        variants: Vec<EnumVariant>,
        /// Storage class / qualifiers.
        storage_class: String,
    },

    /// C variable declaration at function / file scope.
    Variable {
        /// The variable name.
        name: String,
        /// The variable's type.
        ty: Spanned,
        /// Optional initializer expression.
        init: Option<Expr>,
        /// Storage class: `static`, `extern`, `auto`, `register`, `_Thread_local`, etc.
        storage_class: String,
    },
}

/// A struct/union field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructField {
    /// The field's type.
    pub ty: Spanned,
    /// The field's name (may be empty for bitfields without names).
    pub name: Option<String>,
    /// Bitfield width in bits — `None` means a regular field.
    pub bit_width: Option<usize>,
}

/// An enum variant / enumerator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumVariant {
    /// The enumerator name.
    pub name: String,
    /// The assigned value (may be `None` — compiler assigns automatically).
    pub value: Option<Expr>,
}
