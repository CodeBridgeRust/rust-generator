//! Source-language lowering traits and registry.
//!
//! Each supported source language gets its own `SourceLowering` implementation
//! that converts the parsed C/… AST into an intermediate representation
//! (`IrModule`) that the emitter can walk to produce final source code.
//!
//! ```text
//!  ParsedAst ──► select_lowering(language) ──► CLowering
//!                                │                        │
//!                                │                        ▼
//!                                │                  lower() ──► IrModule
//!                                │
//!                                ▼
//!                      (other languages …)
//! ```

mod c;

use crate::error::{Diagnostic, GenerateError};
use crate::input::ParsedAst;
use crate::config::GeneratorConfig;
use c::CLowering;

// ---------------------------------------------------------------------------
// LoweringError — failures specific to the lowering phase
// ---------------------------------------------------------------------------

/// Errors that can occur while lowering a parsed AST to IR.
#[derive(Debug)]
pub enum LoweringError {
    /// The source language is not recognised / has no lowering branch.
    UnknownLanguage {
        language: String,
    },
    /// An error inside a particular lowering implementation.
    Internal(String),
}

impl std::fmt::Display for LoweringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownLanguage { language } => {
                write!(f, "Unknown source language: {language}")
            }
            Self::Internal(msg) => write!(f, "Lowering error: {msg}"),
        }
    }
}

impl std::error::Error for LoweringError {}

impl From<LoweringError> for GenerateError {
    fn from(err: LoweringError) -> Self {
        GenerateError::Internal(err.to_string())
    }
}

// ---------------------------------------------------------------------------
// IrModule — intermediate representation produced by each lowering branch
// ---------------------------------------------------------------------------

/// Intermediate representation of a source file after lowering.
///
/// Each `SourceLowering` implementation converts a `ParsedAst` into this
/// structure so that the emitter has a stable, language-agnostic graph to
/// walk for code generation.
///
/// **MVP shape:** a simple container holding the original AST nodes.
/// Future phases will populate this with typed IR nodes.
#[derive(Debug, Clone, Default)]
pub struct IrModule {
    /// All AST nodes, each annotated with (NodeKind, Option<NodeData>).
    pub nodes: Vec<(crate::ast::NodeKind, Option<crate::ast::NodeData>)>,
}

// ---------------------------------------------------------------------------
// SourceLowering — trait each language branch must implement
// ---------------------------------------------------------------------------

/// Trait for lowering a parsed AST to an intermediate representation.
///
/// Every concrete implementation must be `Send + Sync` so a single
/// instance can be reused across threads.
pub trait SourceLowering: Send + Sync {
    /// Lower the parsed AST into an intermediate representation.
    ///
    /// - `ast` — fully parsed and validated AST (output of `parse_and_validate`).
    /// - `config` — generator configuration (editions, profiles, policies).
    /// - `diagnostics` — caller-allocated Vec; push every warning / unsupported
    ///   construct here so they can be surfaced to the user after lowering.
    ///
    /// Returns `Ok(IrModule)` on success. Errors fall into two buckets:
    /// - Push to `diagnostics` for non-fatal issues (unsupported constructs).
    /// - Return `Err(LoweringError)` for fatal issues (internal errors).
    fn lower(
        &self,
        ast: &ParsedAst,
        config: &GeneratorConfig,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<IrModule, LoweringError>;
}

// ---------------------------------------------------------------------------
// Registry — single point of branch selection
// ---------------------------------------------------------------------------

/// Select the appropriate `SourceLowering` implementation for `language`.
///
/// This is the **only** entry-point for choosing a lowering branch. Every
/// supported language must be registered here (currently only `"c"`).
///
/// # Examples
///
/// ```
/// use rust_generator::mapping::sources::select_lowering;
///
/// let lowering = select_lowering("c");
/// assert!(lowering.is_some());
///
/// let cpp = select_lowering("cpp");
/// assert!(cpp.is_none()); // not yet implemented
/// ```
pub fn select_lowering(language: &str) -> Option<Box<dyn SourceLowering>> {
    match language {
        "c" => Some(Box::new(CLowering)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// select_lowering("c") returns Some with a CLowering instance.
    #[test]
    fn select_c_returns_some() {
        let lowering = select_lowering("c");
        assert!(
            lowering.is_some(),
            "select_lowering(\"c\") should return Some(CLowering)"
        );

        // Verify the trait object is Send + Sync at compile time.
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn SourceLowering>();
    }

    /// select_lowering("cpp") returns None (not yet implemented).
    #[test]
    fn select_cpp_returns_none() {
        let lowering = select_lowering("cpp");
        assert!(
            lowering.is_none(),
            "select_lowering(\"cpp\") should return None"
        );
    }

    /// select_lowering("") returns None.
    #[test]
    fn select_empty_returns_none() {
        let lowering = select_lowering("");
        assert!(lowering.is_none());
    }

    /// IrModule defaults to empty nodes.
    #[test]
    fn ir_module_default_is_empty() {
        let module = IrModule::default();
        assert!(module.nodes.is_empty());
    }

    /// LoweringError displays correctly.
    #[test]
    fn lowering_error_display_unknown_language() {
        let err = LoweringError::UnknownLanguage {
            language: "cpp".to_string(),
        };
        assert!(err.to_string().contains("cpp"));
    }

    /// CLowering::lower() returns Err instead of panicking.
    #[test]
    fn clowering_lower_returns_err_not_panic() {
        let lowering = c::CLowering;

        let ast = crate::input::ParsedAst {
            info: crate::error::AstInfo {
                version: "1.0".into(),
                language: "c".into(),
                source_length: 0,
                node_count: 0,
                root: 0,
                error_count: 0,
                kind_counts: std::collections::BTreeMap::new(),
                unknown_kinds: Vec::new(),
                supported: true,
            },
            node: crate::ast::Node {
                language: "c".into(),
                ast_version: "1.0".into(),
                nodes: Vec::new(),
            },
            error_count: 0,
            node_index: std::collections::HashMap::new(),
            kind_data: Vec::new(),
        };

        let config = crate::config::GeneratorConfig::default();
        let mut diagnostics = Vec::new();

        let result = lowering.lower(&ast, &config, &mut diagnostics);

        assert!(result.is_err(), "CLowering::lower() should return Err, not panic");
        match result.unwrap_err() {
            LoweringError::Internal(msg) => {
                assert!(msg.contains("not yet implemented"));
            }
            LoweringError::UnknownLanguage { language } => {
                panic!("Expected Internal error, got UnknownLanguage({language})");
            }
        }
    }
}
