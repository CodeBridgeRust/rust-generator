//! # rust-generator
//!
//! Rust code generator: transforms C AST JSON (per `ast-schema.json` v1.0)
//! into Rust source code. This crate is the library component of the
//! `rust-generator` workspace — it provides a programmatic API that can be
//! used directly, embedded in `code-bridge`, or exposed via the FFI crate
//! (`rust-generator-ffi`).
//!
//! ## Quick start
//!
//! ```rust,no_run
//! use rust_generator::{create_generator, GenerateInput, GeneratorConfig, GeneratorPlugin};
//!
//! fn generate_rust(ast_json: &str) -> Result<String, Box<dyn std::error::Error>> {
//!     let generator = create_generator(GeneratorConfig::default());
//!     let result = generator.generate(GenerateInput {
//!         ast_json,
//!         config: GeneratorConfig::default(),
//!     })?;
//!     Ok(result.code)
//! }
//! ```
//!
//! Full working example: `examples/embed_into_rust.rs`.
//!
//! ## Architecture
//!
//! The crate exposes a single factory function `create_generator` that
//! returns `Box<dyn GeneratorPlugin>`. The trait defines the contract
//! for all generators (N×M compatibility via `supported_sources()`,
//! `target_language()`, `generate()`, `generate_to_writer()`).
//!
//! Internal modules (`mapping/sources/<lang>/`, `emitter/`, `deser/`) are
//! not part of the public API — consumers depend only on the types and
//! functions exported from the crate root.
//!
//! ## Modules
//!
//! - `config` — all configuration types (`GeneratorConfig`, `RustEdition`, …).
//! - `error` — all error and diagnostic types (`GenerateError`, `Diagnostic`, …).
//! - `diagnostics` — machine-readable diagnostic code constants.
//!
//! ## See also
//!
//! - `docs/generator-api.md` — full API contract.
//! - `docs/ast-compatibility.md` — N×M compatibility model.
//! - `docs/diagnostics.md` — diagnostic code catalogue.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

// Re-export configuration types.
pub mod config;
pub use config::*;

// Re-export error/diagnostic types.
pub mod error;
pub use error::*;

// Re-export diagnostic codes.
pub mod diagnostics;
pub use diagnostics::*;

// AST model and deserialization.
pub mod ast;

// Input pipeline: parse, validate, and index AST JSON.
pub mod input;
pub use input::parse_and_validate;

// ---------------------------------------------------------------------------
// GenerateInput — the input to `generate`/`generate_to_writer`
// ---------------------------------------------------------------------------

/// Input to `GeneratorPlugin::generate` / `generate_to_writer`.
///
/// Does not own the `ast_json` buffer — the caller must keep it alive
/// for the duration of the call.
pub struct GenerateInput<'a> {
    /// AST JSON string. Must be valid UTF-8. May be invalid JSON —
    /// syntax/schema errors become `Err(GenerateError)` or `Ok(…Status: Error)`.
    pub ast_json: &'a str,
    /// Generator configuration (see §3.2 `generator-api.md`).
    pub config: GeneratorConfig,
}

// ---------------------------------------------------------------------------
// GenerateResult — the successful result of generation
// ---------------------------------------------------------------------------

/// Status of the generation run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenerationStatus {
    /// All nodes supported, no error-level diagnostics.
    Success,
    /// Some nodes produced warnings or are unsupported; code is still generated.
    Partial,
    /// Fatal incompatibility (bad version, wrong language, schema error).
    /// Note: `status = Error` is **not** returned when
    /// `ast_errors_fail_on_error = true` — that path uses `Err(…)`.
    Error,
}

/// Metadata about a generation run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerationMetadata {
    pub generator: String,
    pub version: String,
    pub target_language: String,
    pub source_language: String,
    pub ast_version: String,
    pub node_count: usize,
    pub partial: bool,
}

/// The result of a successful generation run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerateResult {
    pub status: GenerationStatus,
    /// Generated Rust source code (empty string when `status = Error`).
    pub code: String,
    /// Structured diagnostics (never mixed with the code itself).
    pub diagnostics: Vec<Diagnostic>,
    /// Metadata about the run.
    pub metadata: GenerationMetadata,
}

// ---------------------------------------------------------------------------
// SourceSupport — N×M compatibility contract
// ---------------------------------------------------------------------------

/// Declaration of a generator's compatibility with one source language.
///
/// Each `SourceSupport` covers one source language and a range of AST
/// versions within a single major version branch.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceSupport {
    /// Source language identifier. Must match the `language` field in
    /// the AST JSON exactly (case-sensitive, no prefix matching).
    pub language: Cow<'static, str>,

    /// Minimum supported AST version (inclusive), semver-like `"MAJOR.MINOR")` string.
    pub min_ast_version: Cow<'static, str>,

    /// Maximum supported AST version (inclusive); `None` means open-ended.
    pub max_ast_version: Option<Cow<'static, str>>,
}

// ---------------------------------------------------------------------------
// GeneratorPlugin — the core trait
// ---------------------------------------------------------------------------

/// Trait implemented by all code generators.
///
/// A generator declares:
/// - `target_language()` — the language it produces (e.g. `"rust"`).
/// - `supported_sources()` — which AST source languages it can consume
///   and over what version range (the N×M contract).
/// - `generate()` / `generate_to_writer()` — the actual transformation.
///
/// All methods are `Send + Sync`-safe: a single instance may be called
/// from multiple threads concurrently (no mutable shared state).
pub trait GeneratorPlugin: Send + Sync {
    /// Returns the target language this generator produces.
    /// For this crate: `"rust"`.
    fn target_language(&self) -> &'static str;

    /// Returns the list of source languages and AST version ranges this
    /// generator accepts. For MVP — exactly one element:
    /// `SourceSupport { language: "c", min_ast_version: "1.0", max_ast_version: None }`.
    fn supported_sources(&self) -> &[SourceSupport];

    /// Full generation: parses AST JSON and produces Rust source code.
    ///
    /// Returns `Err` only for fatal errors:
    /// - incompatible AST version
    /// - unsupported source language
    /// - schema validation failure
    /// - internal panic (caught)
    /// - `AstErrorsFailed` when `ast_errors_fail_on_error = true`
    ///
    /// All syntactic issues and unsupported constructs end up in
    /// `GenerateResult::diagnostics`.
    fn generate(&self, input: GenerateInput<'_>) -> Result<GenerateResult, GenerateError>;

    /// Streaming variant: writes generated code into `writer` as it is emitted.
    ///
    /// The result is identical to `generate()` except that `code` in the
    /// returned `GenerateResult` is always an empty string. This avoids
    /// holding the entire generated code in memory for large ASTs.
    fn generate_to_writer(
        &self,
        input: GenerateInput<'_>,
        writer: &mut dyn std::io::Write,
    ) -> Result<GenerateResult, GenerateError>;
}

// ---------------------------------------------------------------------------
// Factory and convenience functions
// ---------------------------------------------------------------------------

/// Creates a new generator with the given configuration.
///
/// Returns `Box<dyn GeneratorPlugin>` — the exact object that is registered
/// in `code-bridge` (see §7 `generator-api.md`).
pub fn create_generator(_config: GeneratorConfig) -> Box<dyn GeneratorPlugin> {
    // TODO: Implement the actual generator on the next stage.
    // This will contain:
    //  - Deserialization of AST JSON → RawNode → NodeKind + NodeData
    //  - Lowering: mapping/sources/c/*
    //  - Emission: IR → Rust source
    Box::new(RustGenerator {})
}

/// Convenient free-standing wrapper with default config.
///
/// Equivalent to `create_generator(GeneratorConfig::default()).generate(input)`.
pub fn generate(input: GenerateInput<'_>) -> Result<GenerateResult, GenerateError> {
    let generator = create_generator(input.config.clone());
    generator.generate(input)
}

/// Validates AST JSON against `ast-schema.json` v1.0 and returns a summary.
///
/// Does not perform code generation — useful for pre-flight checks,
/// `code-bridge` matching, and CLI `validate` command.
///
/// Returns `Err(ValidationError)` on malformed JSON or structural mismatches.
/// Returns `Ok(AstInfo)` on success, including whether the AST is supported
/// by this generator.
pub fn validate_ast_json(_json: &str) -> Result<AstInfo, ValidationError> {
    // TODO: Implement AST validation on the next stage.
    // This will:
    //  1. Parse JSON → check basic structure (version, language, etc.)
    //  2. Validate each node's (kind, data) pair against the schema
    //  3. Check child index bounds, error index bounds
    //  4. Produce AstInfo with kind_counts, unknown_kinds, supported flag
    //  5. Check against supported_sources() for the `supported` field
    Ok(AstInfo {
        version: "1.0".to_string(),
        language: "c".to_string(),
        source_length: 0,
        node_count: 0,
        root: 0,
        error_count: 0,
        kind_counts: std::collections::BTreeMap::new(),
        unknown_kinds: Vec::new(),
        supported: true,
    })
}

/// Returns metadata about the generator without parsing AST.
///
/// Used by `code-bridge` for pre-flight matching and by the CLI
/// `describe` command. Does not depend on any input AST.
pub fn describe(_config: &GeneratorConfig) -> DescribeInfo {
    // TODO: Populate supported_kinds from codegen-map on next stage.
    // For now, return a minimal metadata object.
    DescribeInfo {
        generator: "rust-generator".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        target_language: "rust".to_string(),
        supported_sources: vec![SourceSupport {
            language: Cow::Owned("c".to_string()),
            min_ast_version: Cow::Owned("1.0".to_string()),
            max_ast_version: None,
        }],
        supported_kinds: Vec::new(),
        limitations: vec![
            "Only C source language is supported (MVP scope)".to_string(),
            "Preprocessor translation: includes supported, defines/fallback to TODO".to_string(),
            "Char literals with lossy UTF-8 produce type-appropriate stubs".to_string(),
        ],
    }
}

// ---------------------------------------------------------------------------
// Internal placeholder: RustGenerator
// ---------------------------------------------------------------------------

/// Placeholder implementation of `GeneratorPlugin`.
///
/// All methods delegate to `todo!()` stubs — the real implementation
/// will be added in the next stage.
struct RustGenerator;

impl GeneratorPlugin for RustGenerator {
    fn target_language(&self) -> &'static str {
        "rust"
    }

    fn supported_sources(&self) -> &[SourceSupport] {
        // MVP: exactly one source support entry for C, AST 1.x.
        static SUPPORTED: [SourceSupport; 1] = [SourceSupport {
            language: Cow::Borrowed("c"),
            min_ast_version: Cow::Borrowed("1.0"),
            max_ast_version: None,
        }];
        &SUPPORTED
    }

    fn generate(&self, _input: GenerateInput<'_>) -> Result<GenerateResult, GenerateError> {
        // TODO: Implement on the next stage.
        // Pipeline:
        //  1. Validate AST language ∈ supported_sources() (defense-in-depth)
        //  2. Validate AST version ∈ [min, max] range
        //  3. Deserialize JSON → RawNode → NodeKind/NodeData
        //  4. Lower each node via mapping/sources/c/*
        //  5. Collect diagnostics and handle ast.errors[]
        //  6. Emit Rust code via emitter/
        //  7. Return GenerateResult with status / code / diagnostics / metadata
        todo!("Stage 2: implement generation pipeline")
    }

    fn generate_to_writer(
        &self,
        _input: GenerateInput<'_>,
        _writer: &mut dyn std::io::Write,
    ) -> Result<GenerateResult, GenerateError> {
        // TODO: Implement on the next stage.
        // Same pipeline as `generate()` but the emitter writes directly
        // to `writer` instead of accumulating into a String.
        // `GenerateResult.code` will be empty.
        todo!("Stage 2: implement streaming writer variant")
    }
}
