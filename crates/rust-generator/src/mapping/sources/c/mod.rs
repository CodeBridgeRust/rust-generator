//! C-language lowering branch (MVP stub).
//!
//! Returns `IrModule::default()` — all fields are empty / default.
//! The real implementation will walk the AST and populate `IrModule::nodes`.

use crate::config::GeneratorConfig;
use crate::error::Diagnostic;
use crate::input::ParsedAst;
use crate::mapping::ir::IrModule;
use crate::mapping::sources::{LoweringError, SourceLowering};

/// Stub C lowering implementation.
///
/// Currently returns a default `IrModule` with no nodes, matching the
/// MVP "empty pipeline" state before each lowering sub-module is wired up.
#[derive(Debug, Clone, Copy, Default)]
pub struct CLowering;

impl SourceLowering for CLowering {
    fn lower(
        &self,
        _ast: &ParsedAst,
        _config: &GeneratorConfig,
        _diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<IrModule, LoweringError> {
        // TODO: Implement full lowering pipeline:
        //  1. Walk ParsedAst.nodes → each (NodeKind, NodeData) pair
        //  2. Group by kind (FunctionDef, StructDecl, TypeAlias, …)
        //  3. Translate C semantics to Rust IR equivalents
        //  4. Populate IrModule.nodes with typed IR nodes
        //  5. Push diagnostics for every unsupported / fallback construct
        //
        // Each sub-module (expr, stmt, types, items, preprocessor) will
        // contribute to IrModule incrementally.
        //
        // For now, return an empty module so the pipeline doesn't break.
        Ok(IrModule::default())
    }
}
