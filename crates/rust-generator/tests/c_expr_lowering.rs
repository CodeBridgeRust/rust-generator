//! Task 5.3 — C lowering of basic expressions and literals (ТЗ §13.7,
//! `docs/codegen-map.md` §3.7–§3.8).
//!
//! Snapshot tests (AST JSON → emitted Rust) through the full public pipeline:
//! - `ident_keyword`  — Rust-keyword identifier renamed with the configured
//!   suffix (`match` → `match_`) plus `I_KEYWORD_RENAMED` (info, constraint #1).
//! - `bin_add`        — signed `+` under `overflow_strategy = RustDefault`
//!   carries `W_SEMANTIC_LOSS_SIGNED_OVERFLOW` (warning, constraint #2).
//! - `unary_inc`      — postfix `x++` in value position lowers to the block
//!   `{ let __t = x; x += 1; __t }` (constraint #3); in statement position it
//!   collapses to the plain `x += 1`.
//! - `unary_deref`    — `*p` becomes `IrExpr::Deref`, rendered as the locally
//!   `unsafe`-wrapped `unsafe { (*p) }` (constraint #3).

use rust_generator::{
    create_generator, GenerateInput, GenerateResult, GenerationStatus, GeneratorConfig,
    Severity,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn generate(ast_json: &str) -> GenerateResult {
    create_generator(GeneratorConfig::default())
        .generate(GenerateInput {
            ast_json,
            config: GeneratorConfig::default(),
        })
        .expect("pipeline must not error")
}

/// `int match;\nint kw(void) { return match; }` — the identifier `match`
/// collides with a Rust keyword.
const IDENT_KEYWORD_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 40, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":40}, "children": [1,2], "data": null },
        { "kind": "VariableDeclaration", "span": {"start":0,"end":11}, "children": [3],
          "data": { "type": "VariableDecl", "name": "match", "storage_class": "" } },
        { "kind": "FunctionDefinition", "span": {"start":11,"end":40}, "children": [5,4],
          "data": { "type": "FunctionDef", "name": "kw", "storage_class": "" } },
        { "kind": "TypeSpecifier", "span": {"start":0,"end":3}, "children": [8], "data": null },
        { "kind": "TypeSpecifier", "span": {"start":11,"end":14}, "children": [8], "data": null },
        { "kind": "CompoundStatement", "span": {"start":22,"end":40}, "children": [6], "data": null },
        { "kind": "ReturnStatement", "span": {"start":24,"end":38}, "children": [7], "data": null },
        { "kind": "Identifier", "span": {"start":31,"end":36}, "children": [],
          "data": { "type": "Identifier", "name": "match" } },
        { "kind": "Identifier", "span": {"start":0,"end":3}, "children": [],
          "data": { "type": "Identifier", "name": "int" } }
    ],
    "errors": []
}"#;

/// `int add(void) { return 1 + 2; }` — plain signed integer addition.
const BIN_ADD_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 35, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":35}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":35}, "children": [3,2],
          "data": { "type": "FunctionDef", "name": "add", "storage_class": "" } },
        { "kind": "TypeSpecifier", "span": {"start":0,"end":3}, "children": [7], "data": null },
        { "kind": "CompoundStatement", "span": {"start":15,"end":35}, "children": [4], "data": null },
        { "kind": "ReturnStatement", "span": {"start":17,"end":33}, "children": [5], "data": null },
        { "kind": "BinaryExpr", "span": {"start":24,"end":29}, "children": [6,8],
          "data": { "type": "BinaryExpr", "op": "+" } },
        { "kind": "IntegerLiteral", "span": {"start":24,"end":25}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },
        { "kind": "Identifier", "span": {"start":0,"end":3}, "children": [],
          "data": { "type": "Identifier", "name": "int" } },
        { "kind": "IntegerLiteral", "span": {"start":28,"end":29}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "2" } }
    ],
    "errors": []
}"#;

/// `int counter;\nint bump(void) { counter++; return counter++; }` — postfix
/// `++` in statement position (plain form) and value position (temp block).
const UNARY_INC_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 60, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":60}, "children": [1,2], "data": null },
        { "kind": "VariableDeclaration", "span": {"start":0,"end":12}, "children": [5],
          "data": { "type": "VariableDecl", "name": "counter", "storage_class": "" } },
        { "kind": "FunctionDefinition", "span": {"start":13,"end":60}, "children": [7,6],
          "data": { "type": "FunctionDef", "name": "bump", "storage_class": "" } },
        { "kind": "ExpressionStatement", "span": {"start":29,"end":37}, "children": [8], "data": null },
        { "kind": "ReturnStatement", "span": {"start":38,"end":58}, "children": [9], "data": null },
        { "kind": "TypeSpecifier", "span": {"start":0,"end":3}, "children": [12], "data": null },
        { "kind": "TypeSpecifier", "span": {"start":13,"end":16}, "children": [12], "data": null },
        { "kind": "CompoundStatement", "span": {"start":27,"end":60}, "children": [3,4], "data": null },
        { "kind": "UnaryExpr", "span": {"start":29,"end":36}, "children": [10],
          "data": { "type": "UnaryExpr", "op": "++", "prefix": false } },
        { "kind": "UnaryExpr", "span": {"start":51,"end":58}, "children": [11],
          "data": { "type": "UnaryExpr", "op": "++", "prefix": false } },
        { "kind": "Identifier", "span": {"start":29,"end":36}, "children": [],
          "data": { "type": "Identifier", "name": "counter" } },
        { "kind": "Identifier", "span": {"start":51,"end":58}, "children": [],
          "data": { "type": "Identifier", "name": "counter" } },
        { "kind": "Identifier", "span": {"start":0,"end":3}, "children": [],
          "data": { "type": "Identifier", "name": "int" } }
    ],
    "errors": []
}"#;

/// `int deref(int *p) { return *p; }` — dereference of a pointer parameter.
const UNARY_DEREF_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 37, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":37}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":37}, "children": [2,3,6],
          "data": { "type": "FunctionDef", "name": "deref", "storage_class": "" } },
        { "kind": "TypeSpecifier", "span": {"start":0,"end":3}, "children": [8], "data": null },
        { "kind": "ParameterDeclaration", "span": {"start":12,"end":18}, "children": [4],
          "data": { "type": "ParameterDecl", "name": "p" } },
        { "kind": "PointerType", "span": {"start":12,"end":17}, "children": [5], "data": null },
        { "kind": "TypeSpecifier", "span": {"start":12,"end":15}, "children": [8], "data": null },
        { "kind": "CompoundStatement", "span": {"start":20,"end":37}, "children": [7], "data": null },
        { "kind": "ReturnStatement", "span": {"start":22,"end":35}, "children": [9], "data": null },
        { "kind": "Identifier", "span": {"start":0,"end":3}, "children": [],
          "data": { "type": "Identifier", "name": "int" } },
        { "kind": "UnaryExpr", "span": {"start":29,"end":31}, "children": [10],
          "data": { "type": "UnaryExpr", "op": "*", "prefix": true } },
        { "kind": "Identifier", "span": {"start":30,"end":31}, "children": [],
          "data": { "type": "Identifier", "name": "p" } }
    ],
    "errors": []
}"#;

// ---------------------------------------------------------------------------
// ident_keyword — keyword identifier → `match_` + I_KEYWORD_RENAMED (info)
// ---------------------------------------------------------------------------

#[test]
fn ident_keyword() {
    let result = generate(IDENT_KEYWORD_AST);

    assert_eq!(result.status, GenerationStatus::Success);
    assert!(
        result.diagnostics.iter().any(|d| d.code == rust_generator::I_KEYWORD_RENAMED
            && d.severity == Severity::Info),
        "keyword identifier must carry I_KEYWORD_RENAMED (info): {:?}",
        result.diagnostics
    );
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Warning),
        "renaming is info-only: {:?}",
        result.diagnostics
    );

    let code = &result.code;
    // Constraint #1: `match` → `match_` with the default `keyword_suffix = "_"`.
    assert!(code.contains("match_"), "renamed identifier must be emitted: {code}");
    assert!(code.contains("return match_;"), "value position: {code}");
    assert!(
        !code.contains(" match;") && !code.contains("return match;"),
        "bare `match` must not reach the output: {code}"
    );
}

// ---------------------------------------------------------------------------
// bin_add — signed `+` under RustDefault → W_SEMANTIC_LOSS_SIGNED_OVERFLOW
// ---------------------------------------------------------------------------

#[test]
fn bin_add() {
    let result = generate(BIN_ADD_AST);

    // Constraint #2: the mandated warning makes the run Partial (docs §9.2).
    assert_eq!(result.status, GenerationStatus::Partial);
    assert!(
        result.diagnostics.iter().any(|d| d.code
            == rust_generator::W_SEMANTIC_LOSS_SIGNED_OVERFLOW
            && d.severity == Severity::Warning),
        "signed `+` must warn W_SEMANTIC_LOSS_SIGNED_OVERFLOW: {:?}",
        result.diagnostics
    );

    let code = &result.code;
    assert!(code.contains("return (1 + 2);"), "identity operator mapping: {code}");
}

// ---------------------------------------------------------------------------
// unary_inc — postfix ++ value position → temp block; statement position →
// plain `counter += 1`
// ---------------------------------------------------------------------------

#[test]
fn unary_inc() {
    let result = generate(UNARY_INC_AST);

    assert_eq!(result.status, GenerationStatus::Success);
    assert!(
        result.diagnostics.is_empty(),
        "increment lowering emits no diagnostics: {:?}",
        result.diagnostics
    );

    let code = &result.code;
    // Constraint #3, value position: `{ let __t = x; x += 1; __t }`.
    assert!(
        code.contains("return { let __t = counter; counter += 1; __t };"),
        "postfix ++ in value position must keep the old value via __t: {code}"
    );
    // Statement position: the value is discarded, so the plain in-place form
    // is used and exactly one temp block (the `return` one) exists.
    assert!(code.contains("counter += 1;"), "in-place statement form: {code}");
    assert_eq!(
        code.matches("let __t").count(),
        1,
        "only the value-position ++ gets the temp block: {code}"
    );
}

// ---------------------------------------------------------------------------
// unary_inc_stmt — statement-position ++ has no temp block
// ---------------------------------------------------------------------------

#[test]
fn unary_inc_stmt() {
    let result = generate(UNARY_INC_AST);
    let code = &result.code;
    assert!(
        code.contains("counter += 1;"),
        "discarded-value ++ lowers in place: {code}"
    );
}

// ---------------------------------------------------------------------------
// unary_deref — `*p` → IrExpr::Deref → `unsafe { (*p) }`
// ---------------------------------------------------------------------------

#[test]
fn unary_deref() {
    let result = generate(UNARY_DEREF_AST);

    assert_eq!(result.status, GenerationStatus::Success);
    assert!(
        result.diagnostics.is_empty(),
        "deref of a typed pointer needs no diagnostics: {:?}",
        result.diagnostics
    );

    let code = &result.code;
    // Constraint #3: deref is unsafe-localised, never a bare `*p`.
    assert!(
        code.contains("unsafe { (*p) }"),
        "`*p` must render as a locally unsafe deref: {code}"
    );
    assert!(code.contains("return unsafe { (*p) };"), "value position: {code}");
}
