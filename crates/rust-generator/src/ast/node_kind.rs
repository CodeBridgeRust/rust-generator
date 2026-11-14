//! All node kinds from the AST JSON schema.
//!
//! Each variant matches the `NodeKind` enum values in the JSON schema exactly.
//! Structural kinds (no payload) are distinguished from data-carrying kinds
//! via `is_structural()`.

use serde::Deserialize;

/// All AST node kinds, matching the `NodeKind` JSON schema enum.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum NodeKind {
    // --- Translational unit ---
    TranslationUnit,

    // --- Declarations and definitions ---
    FunctionDefinition,
    VariableDeclaration,
    ParameterDeclaration,
    TypedefDeclaration,
    StructDeclaration,
    UnionDeclaration,
    EnumDeclaration,
    Enumerator,

    // --- Statements (structural, no payload) ---
    CompoundStatement,
    IfStatement,
    WhileStatement,
    DoWhileStatement,
    ForStatement,
    SwitchStatement,
    CaseStatement,
    DefaultStatement,
    ReturnStatement,
    BreakStatement,
    ContinueStatement,
    GotoStatement,
    LabelStatement,
    ExpressionStatement,
    NullStatement,

    // --- Expressions ---
    Identifier,
    IntegerLiteral,
    FloatLiteral,
    StringLiteral,
    CharLiteral,
    BinaryExpr,
    UnaryExpr,
    AssignmentExpr,
    CallExpr,
    MemberExpr,
    IndexExpr,
    CastExpr,
    TernaryExpr,
    SizeofExpr,
    ParenExpr,

    // --- Type specifiers (structural, no payload) ---
    TypeSpecifier,
    PointerType,
    ArrayType,
    FunctionType,
    InitializerList,

    // --- Preprocessor ---
    PreprocessorInclude,
    PreprocessorDefine,
    PreprocessorUndef,
    PreprocessorIf,
    PreprocessorIfdef,
    PreprocessorIfndef,
    PreprocessorElse,
    PreprocessorElif,
    PreprocessorEndif,
    PreprocessorPragma,
    PreprocessorLine,
    PreprocessorError,
    PreprocessorWarning,

    // --- Error recovery ---
    ErrorNode,
}

impl NodeKind {
    /// Returns `true for kinds that carry no payload (`data` must be null/absent).
    ///
    /// Mirrors the structural-kinds oneOf branch from the JSON schema.
    pub fn is_structural(&self) -> bool {
        matches!(
            self,
            NodeKind::TranslationUnit
                | NodeKind::CompoundStatement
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
                | NodeKind::ParenExpr
                | NodeKind::TypeSpecifier
                | NodeKind::PointerType
                | NodeKind::ArrayType
                | NodeKind::FunctionType
                | NodeKind::InitializerList
        )
    }
}
