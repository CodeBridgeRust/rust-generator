//! CLI e2e tests (`assert_cmd`) — exit-code coverage per ТЗ §10.4 and
//! `docs/diagnostics.md` §5.2/§6, plus the config priority (CLI > env > TOML >
//! defaults) and the `describe --json` contract.
//!
//! Run with: `cargo test -p rust-generator-cli --test cli_e2e`.

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/cli_e2e")
        .join(name)
}

fn cli() -> Command {
    Command::cargo_bin("rust-generator").expect("CLI binary must be built")
}

// ---------------------------------------------------------------------------
// Exit code 0 — success
// ---------------------------------------------------------------------------

#[test]
fn generate_success_exits_0() {
    cli()
        .arg("generate")
        .arg(fixture("valid.json"))
        .assert()
        .success()
        .code(0);
}

#[test]
fn validate_success_exits_0() {
    cli()
        .arg("validate")
        .arg(fixture("valid.json"))
        .assert()
        .success()
        .code(0);
}

#[test]
fn describe_exits_0() {
    cli().arg("describe").assert().success().code(0);
}

// ---------------------------------------------------------------------------
// Exit code 1 — fatal / I/O
// ---------------------------------------------------------------------------

#[test]
fn missing_input_file_exits_1() {
    cli()
        .arg("generate")
        .arg(fixture("does_not_exist.json"))
        .assert()
        .code(1);
}

#[test]
fn unwritable_output_exits_1() {
    cli()
        .arg("generate")
        .arg(fixture("valid.json"))
        .arg("-o")
        .arg("/nonexistent-dir-for-cli-e2e/out.rs")
        .assert()
        .code(1);
}

// ---------------------------------------------------------------------------
// Exit code 2 — argument errors
// ---------------------------------------------------------------------------

#[test]
fn missing_ast_argument_exits_2() {
    cli().arg("generate").assert().code(2);
}

#[test]
fn no_subcommand_exits_2() {
    cli().assert().code(2);
}

/// `--include-comments` was removed from the MVP CLI (ТЗ §0.5): it must be
/// rejected as an unknown flag, not silently accepted.
#[test]
fn include_comments_flag_is_absent_exits_2() {
    cli()
        .arg("generate")
        .arg(fixture("valid.json"))
        .arg("--include-comments")
        .assert()
        .code(2);
}

#[test]
fn invalid_edition_value_exits_2() {
    cli()
        .arg("generate")
        .arg(fixture("valid.json"))
        .arg("--edition")
        .arg("2018")
        .assert()
        .code(2);
}

// ---------------------------------------------------------------------------
// Exit code 3 — AST incompatible
// ---------------------------------------------------------------------------

#[test]
fn unsupported_language_exits_3() {
    cli()
        .arg("generate")
        .arg(fixture("bad_language.json"))
        .assert()
        .code(3);
}

#[test]
fn unsupported_ast_version_exits_3() {
    cli()
        .arg("generate")
        .arg(fixture("bad_version.json"))
        .assert()
        .code(3);
}

#[test]
fn invalid_json_exits_3() {
    cli()
        .arg("generate")
        .arg(fixture("invalid_json.json"))
        .assert()
        .code(3);
}

/// Unknown `kind` without `--allow-unsupported` is `E_UNKNOWN_NODE_KIND` → 3.
#[test]
fn unknown_kind_without_allow_unsupported_exits_3() {
    cli()
        .arg("generate")
        .arg(fixture("unknown_kind.json"))
        .assert()
        .code(3);
}

#[test]
fn validate_incompatible_ast_exits_3() {
    cli()
        .arg("validate")
        .arg(fixture("bad_language.json"))
        .assert()
        .code(3);
}

// ---------------------------------------------------------------------------
// Exit code 4 — unsupported constructs / warnings
// ---------------------------------------------------------------------------

/// `W_UNSUPPORTED_CONSTRUCT` exits 4 even without `--fail-on-warning`.
#[test]
fn unsupported_construct_exits_4() {
    cli()
        .arg("generate")
        .arg(fixture("unsupported.json"))
        .assert()
        .code(4);
}

/// A plain warning exits 0 by default and 4 with `--fail-on-warning`.
#[test]
fn warning_exits_0_without_fail_on_warning() {
    cli()
        .arg("generate")
        .arg(fixture("preprocessor.json"))
        .assert()
        .success()
        .code(0);
}

#[test]
fn warning_with_fail_on_warning_exits_4() {
    cli()
        .arg("generate")
        .arg(fixture("preprocessor.json"))
        .arg("--fail-on-warning")
        .assert()
        .code(4);
}

// ---------------------------------------------------------------------------
// Config priority: CLI > env > TOML > defaults
// ---------------------------------------------------------------------------

/// `fail_on_warning` is observable through the exit code, so the three layers
/// are checked through it on the same warning-producing fixture.
#[test]
fn config_priority_cli_beats_env_beats_toml() {
    let toml = fixture("config_fail_on_warning.toml");
    let ast = fixture("preprocessor.json");

    // TOML beats defaults.
    cli()
        .arg("generate")
        .arg(&ast)
        .arg("--config")
        .arg(&toml)
        .assert()
        .code(4);

    // env beats TOML.
    cli()
        .arg("generate")
        .arg(&ast)
        .arg("--config")
        .arg(&toml)
        .env("RUST_GENERATOR_FAIL_ON_WARNING", "0")
        .assert()
        .code(0);

    // CLI beats env.
    cli()
        .arg("generate")
        .arg(&ast)
        .arg("--config")
        .arg(&toml)
        .env("RUST_GENERATOR_FAIL_ON_WARNING", "0")
        .arg("--fail-on-warning")
        .assert()
        .code(4);
}

/// An invalid env value warns (`W_CONFIG_INVALID_ENV`) and falls back to the
/// next lower layer (TOML here), without changing the exit code by itself.
#[test]
fn invalid_env_warns_and_falls_back_to_toml() {
    cli()
        .arg("generate")
        .arg(fixture("preprocessor.json"))
        .arg("--config")
        .arg(fixture("config_fail_on_warning.toml"))
        .env("RUST_GENERATOR_FAIL_ON_WARNING", "maybe")
        .assert()
        .code(4)
        .stderr(predicate::str::contains("W_CONFIG_INVALID_ENV"));
}

// ---------------------------------------------------------------------------
// `describe --json`
// ---------------------------------------------------------------------------

/// DoD: `max_ast_version` is present as `null`, not an omitted key.
#[test]
fn describe_json_keeps_null_max_ast_version() {
    let output = cli()
        .arg("describe")
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let text = String::from_utf8_lossy(&output).into_owned();
    let info: serde_json::Value =
        serde_json::from_str(&text).expect("describe --json must be JSON");
    let source = info["supported_sources"]
        .as_array()
        .expect("supported_sources array");
    assert_eq!(source.len(), 1);
    let source = &source[0];
    assert_eq!(source["language"], "c");
    assert_eq!(source["min_ast_version"], "1.0");
    assert!(
        source.get("max_ast_version").is_some(),
        "max_ast_version key must be present"
    );
    assert!(source["max_ast_version"].is_null());
    assert!(!info["supported_kinds"].as_array().unwrap().is_empty());
}
