//! Task 4.4 — compile tests: generated Rust must build with
//! `rustc --edition 2021 -D warnings` (ТЗ §35 / decision #35).
//!
//! Wired as the `compile_generated` test target of the `rust-generator`
//! crate (`[[test]]` in `crates/rust-generator/Cargo.toml`).

use std::fs;
use std::path::Path;
use std::process::Command;

use rust_generator::{
    create_generator, GenerateInput, GenerateResult, GenerationStatus, GeneratorConfig,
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

/// Compile `code` with `rustc -D warnings`; any warning is a failure.
fn compile_deny_warnings(code: &str, tag: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(tag);
    fs::create_dir_all(&dir).expect("CARGO_TARGET_TMPDIR must be writable");
    let file = dir.join("generated.rs");
    fs::write(&file, code).expect("write generated code");

    let output = Command::new("rustc")
        .arg("--edition")
        .arg("2021")
        .arg("-D")
        .arg("warnings")
        .arg("--crate-type")
        .arg("lib")
        .arg("--emit=metadata")
        .arg("-o")
        .arg(dir.join("generated.rmeta"))
        .arg(&file)
        .output()
        .expect("rustc must be available in PATH");

    assert!(
        output.status.success(),
        "rustc rejected the generated code:\n--- stderr ---\n{}\n--- code ---\n{}",
        String::from_utf8_lossy(&output.stderr),
        code
    );
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// `void state_test(void) { goto skip; 1; skip: 2; }` — forward goto.
const STATE_MACHINE_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 44, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":44}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":44}, "children": [2],
          "data": { "type": "FunctionDef", "name": "state_test", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":24,"end":44}, "children": [3,4,5], "data": null },

        { "kind": "GotoStatement", "span": {"start":26,"end":32}, "children": [7], "data": null },
        { "kind": "ExpressionStatement", "span": {"start":33,"end":35}, "children": [8], "data": null },
        { "kind": "LabelStatement", "span": {"start":36,"end":43}, "children": [6,9], "data": null },
        { "kind": "Identifier", "span": {"start":36,"end":40}, "children": [],
          "data": { "type": "Identifier", "name": "skip" } },
        { "kind": "Identifier", "span": {"start":31,"end":35}, "children": [],
          "data": { "type": "Identifier", "name": "skip" } },
        { "kind": "IntegerLiteral", "span": {"start":33,"end":34}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },
        { "kind": "ExpressionStatement", "span": {"start":42,"end":43}, "children": [10], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":42,"end":43}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "2" } }
    ],
    "errors": []
}"#;

/// `void state_loop(void) { goto body; test: ; body: goto test; }` — backward
/// goto (loop expressed through the state machine).
const STATE_LOOP_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 48, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":48}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":48}, "children": [2],
          "data": { "type": "FunctionDef", "name": "state_loop", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":26,"end":48}, "children": [3,4,6], "data": null },

        { "kind": "GotoStatement", "span": {"start":28,"end":34}, "children": [8], "data": null },
        { "kind": "LabelStatement", "span": {"start":35,"end":41}, "children": [5,9], "data": null },
        { "kind": "Identifier", "span": {"start":35,"end":39}, "children": [],
          "data": { "type": "Identifier", "name": "test" } },
        { "kind": "LabelStatement", "span": {"start":42,"end":47}, "children": [7,10], "data": null },
        { "kind": "Identifier", "span": {"start":42,"end":46}, "children": [],
          "data": { "type": "Identifier", "name": "body" } },
        { "kind": "Identifier", "span": {"start":33,"end":37}, "children": [],
          "data": { "type": "Identifier", "name": "body" } },
        { "kind": "NullStatement", "span": {"start":41,"end":42}, "children": [], "data": null },
        { "kind": "GotoStatement", "span": {"start":45,"end":47}, "children": [11], "data": null },
        { "kind": "Identifier", "span": {"start":45,"end":48}, "children": [],
          "data": { "type": "Identifier", "name": "test" } }
    ],
    "errors": []
}"#;

/// `void swf(void) { switch (1) { case 1: 5; case 2: 6; break; default: 7; } }`
const SWITCH_FALLTHROUGH_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 60, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":60}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":60}, "children": [2],
          "data": { "type": "FunctionDef", "name": "swf", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":20,"end":60}, "children": [3], "data": null },

        { "kind": "SwitchStatement", "span": {"start":22,"end":59}, "children": [4,5,8,12], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":29,"end":30}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },

        { "kind": "CaseStatement", "span": {"start":32,"end":41}, "children": [6,7], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":37,"end":38}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },
        { "kind": "ExpressionStatement", "span": {"start":40,"end":41}, "children": [14], "data": null },

        { "kind": "CaseStatement", "span": {"start":43,"end":55}, "children": [9,10,11], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":48,"end":49}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "2" } },
        { "kind": "ExpressionStatement", "span": {"start":51,"end":52}, "children": [15], "data": null },
        { "kind": "BreakStatement", "span": {"start":53,"end":55}, "children": [], "data": null },

        { "kind": "DefaultStatement", "span": {"start":56,"end":59}, "children": [13], "data": null },
        { "kind": "ExpressionStatement", "span": {"start":57,"end":59}, "children": [16], "data": null },

        { "kind": "IntegerLiteral", "span": {"start":40,"end":41}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "5" } },
        { "kind": "IntegerLiteral", "span": {"start":51,"end":52}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "6" } },
        { "kind": "IntegerLiteral", "span": {"start":58,"end":59}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "7" } }
    ],
    "errors": []
}"#;

/// `void sw(void) { switch (1) { case 1: 5; break; case 2: 6; break; default: 7; } }`
const SWITCH_MATCH_AST: &str = r#"{
    "version": "1.0", "language": "c", "source_length": 64, "root": 0,
    "nodes": [
        { "kind": "TranslationUnit", "span": {"start":0,"end":64}, "children": [1], "data": null },
        { "kind": "FunctionDefinition", "span": {"start":0,"end":64}, "children": [2],
          "data": { "type": "FunctionDef", "name": "sw", "storage_class": "" } },
        { "kind": "CompoundStatement", "span": {"start":20,"end":64}, "children": [3], "data": null },

        { "kind": "SwitchStatement", "span": {"start":22,"end":63}, "children": [4,5,9,13], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":29,"end":30}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },

        { "kind": "CaseStatement", "span": {"start":32,"end":44}, "children": [6,7,8], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":37,"end":38}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "1" } },
        { "kind": "ExpressionStatement", "span": {"start":40,"end":41}, "children": [15], "data": null },
        { "kind": "BreakStatement", "span": {"start":42,"end":44}, "children": [], "data": null },

        { "kind": "CaseStatement", "span": {"start":46,"end":58}, "children": [10,11,12], "data": null },
        { "kind": "IntegerLiteral", "span": {"start":51,"end":52}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "2" } },
        { "kind": "ExpressionStatement", "span": {"start":53,"end":55}, "children": [16], "data": null },
        { "kind": "BreakStatement", "span": {"start":56,"end":58}, "children": [], "data": null },

        { "kind": "DefaultStatement", "span": {"start":60,"end":63}, "children": [14], "data": null },
        { "kind": "ExpressionStatement", "span": {"start":61,"end":63}, "children": [17], "data": null },

        { "kind": "IntegerLiteral", "span": {"start":40,"end":41}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "5" } },
        { "kind": "IntegerLiteral", "span": {"start":54,"end":55}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "6" } },
        { "kind": "IntegerLiteral", "span": {"start":62,"end":63}, "children": [],
          "data": { "type": "IntegerLiteral", "value": "7" } }
    ],
    "errors": []
}"#;

// ---------------------------------------------------------------------------
// state_machine — goto machine compiles; `__state` is function-local
// ---------------------------------------------------------------------------

#[test]
fn state_machine() {
    let result = generate(STATE_MACHINE_AST);
    assert_eq!(result.status, GenerationStatus::Success);

    let code = &result.code;

    // Hard constraint #2: `__state` is a binding inside `fn`, not a module item.
    let fn_pos = code.find("fn state_test").expect("function present");
    let state_pos = code
        .find("let mut __state: u32 = 0;")
        .expect("__state binding generated");
    assert!(
        state_pos > fn_pos,
        "__state must be a function-local: {code}"
    );
    assert!(
        !code.contains("static mut __state") && !code.contains("static __state"),
        "__state must never be a module-level static: {code}"
    );
    assert!(code.contains("loop {"), "state loop present: {code}");
    assert!(code.contains("match __state {"), "state dispatch: {code}");

    compile_deny_warnings(code, "state_machine");
}

#[test]
fn goto_backward_compiles() {
    let result = generate(STATE_LOOP_AST);
    assert_eq!(result.status, GenerationStatus::Success);

    let code = &result.code;
    assert!(code.contains("let mut __state: u32 = 0;"), "{code}");
    assert!(code.contains("match __state {"), "{code}");

    compile_deny_warnings(code, "state_machine_backward");
}

// ---------------------------------------------------------------------------
// switch — both forms compile under `-D warnings`
// ---------------------------------------------------------------------------

#[test]
fn switch_match_compiles() {
    let result = generate(SWITCH_MATCH_AST);
    assert_eq!(result.status, GenerationStatus::Success);
    assert!(result.code.contains("match 1 {"), "{}", result.code);
    compile_deny_warnings(&result.code, "switch_match");
}

#[test]
fn switch_fallthrough_compiles() {
    let result = generate(SWITCH_FALLTHROUGH_AST);
    assert_eq!(result.status, GenerationStatus::Success);

    let code = &result.code;
    assert!(code.contains("'sw: loop {"), "labeled loop: {code}");
    compile_deny_warnings(code, "switch_fallthrough");
}
