//! Task 4.3 — C lowering of control-flow statements (ТЗ §13, `docs/codegen-map.md` §3.6).
//!
//! Snapshot tests (AST JSON → emitted Rust) through the full public pipeline:
//! - `for_canonical` — `for (i = 0; i < 10; i++)` → `IrStmt::ForRange` → `for i in 0..10 { }`.
//! - `do_while`      — `do { } while (0)` → `IrStmt::Loop` + trailing `if !((0) != 0) { break; }`.
//!
//! Conditions carry C truthiness through `IrExpr::Truthy(x)` → `(x) != 0`; the
//! `do-while` exit negates it with `UnaryExpr("!", Truthy(x))`.

use rust_generator::{create_generator, GenerateInput, GenerateResult, GenerationStatus, GeneratorConfig};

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

/// `void loop_test(void) { for (int i = 0; i < 10; i++) { } }`
const FOR_CANONICAL_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 44, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":44}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":44}, "children": [2],
          "data": { "type": "FunctionDef", "name": "loop_test", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":20,"end":44}, "children": [3], "data": null },

        { "kind": "ForStatement", "span": {"start":22,"end":42}, "children": [4,5,6,7], "data": null },
        { "kind": "VariableDeclaration", "span": {"start":27,"end":33}, "children": [8],
          "data": { "type": "VariableDecl", "name": "i", "storage_class": "" } },
        { "kind": "BinaryExpr", "span": {"start":35,"end":40}, "children": [9,10],
          "data": { "type": "BinaryExpr", "op": "<" } },
        { "kind": "UnaryExpr", "span": {"start":41,"end":43}, "children": [11],
          "data": { "type": "UnaryExpr", "op": "++", "prefix": false } },
        { "kind": "CompoundStatement", "span": {"start":43,"end":44}, "children": [], "data": null },

        { "kind": "IntegerLiteral", "span": {"start":31,"end":32}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "0" } },
        { "kind": "Identifier", "span": {"start":35,"end":36}, "children": [],
          "data": { "type": "Identifier", "name": "i" } },
        { "kind": "IntegerLiteral", "span": {"start":39,"end":41}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "10" } },
        { "kind": "Identifier", "span": {"start":42,"end":43}, "children": [],
          "data": { "type": "Identifier", "name": "i" } }
    ],
    "errors": []
}"#;

/// `void do_test(void) { do { ; } while (0); }`
const DO_WHILE_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 34, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":34}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":34}, "children": [2],
          "data": { "type": "FunctionDef", "name": "do_test", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":20,"end":34}, "children": [3], "data": null },

        { "kind": "DoWhileStatement", "span": {"start":22,"end":33}, "children": [4,6], "data": null },
        { "kind": "CompoundStatement", "span": {"start":25,"end":27}, "children": [5], "data": null },
        { "kind": "NullStatement", "span": {"start":26,"end":27}, "children": [], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":31,"end":32}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "0" } }
    ],
    "errors": []
}"#;

// ---------------------------------------------------------------------------
// for_canonical
// ---------------------------------------------------------------------------

#[test]
fn for_canonical() {
    let result = generate(FOR_CANONICAL_AST);

    assert_eq!(result.status, GenerationStatus::Success);
    assert!(result.diagnostics.is_empty(), "canonical for: no diagnostics");
    assert_eq!(
        result.code,
        "pub unsafe extern \"C\" fn loop_test() {\n\
         \x20   for i in 0..10 {\n\
         \x20   }\n\
         }\n",
        "a canonical for (v = 0; v < 10; v++) lowers to a Rust range loop"
    );
}

// ---------------------------------------------------------------------------
// do_while
// ---------------------------------------------------------------------------

#[test]
fn do_while() {
    let result = generate(DO_WHILE_AST);

    assert_eq!(result.status, GenerationStatus::Success);
    assert!(result.diagnostics.is_empty(), "do-while: no diagnostics");
    assert_eq!(
        result.code,
        "pub unsafe extern \"C\" fn do_test() {\n\
         \x20   loop {\n\
         \x20       if !((0) != 0) {\n\
         \x20           break;\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
        "do-while lowers to a loop with a trailing negated-condition break"
    );
}
