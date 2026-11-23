//! C-language lowering branch.
//!
//! Implemented so far (task 4.1): type lowering (`types.rs` — `TypeSpecifier`,
//! `PointerType`, `ArrayType`, `FunctionType`, typedef chains) and
//! `TypedefDeclaration` items. Every other top-level kind (functions,
//! variables, aggregates, preprocessor) is wired in later lowering tasks and
//! is skipped here, so the pipeline keeps producing a valid — possibly empty —
//! `IrModule` for them.

mod types;

use crate::ast::{NodeData, NodeId, NodeKind};
use crate::config::GeneratorConfig;
use crate::error::Diagnostic;
use crate::input::ParsedAst;
use crate::mapping::ir::{IrItem, IrModule, Item, Spanned};
use crate::mapping::sources::{LoweringError, SourceLowering};

use types::TypeCtx;

/// C lowering implementation.
#[derive(Debug, Clone, Copy, Default)]
pub struct CLowering;

impl SourceLowering for CLowering {
    fn language(&self) -> &'static str {
        "c"
    }

    fn lower(
        &self,
        ast: &ParsedAst,
        config: &GeneratorConfig,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<IrModule, LoweringError> {
        let mut module = IrModule::default();

        // An AST without nodes has no resolvable root — empty module.
        let root_idx = match ast.node_index.get(&NodeId(ast.info.root)) {
            Some(&idx) if ast.node.nodes.get(idx).is_some() => idx,
            _ => return Ok(module),
        };

        let mut ctx = TypeCtx::new(ast, config, diagnostics);

        // `TranslationUnit` children in document order (no reordering, §3.1).
        for idx in ctx.child_indices(root_idx) {
            let (kind, data) = ast.kind_data[idx].clone();
            module.nodes.push((kind.clone(), data.clone())); // raw scratch space

            // FunctionDefinition / VariableDeclaration / Struct/Union/Enum
            // / Preprocessor*: lowered in tasks 4.2+ — skipped for now.
            if kind == NodeKind::TypedefDeclaration {
                let name = match data {
                    Some(NodeData::TypedefDecl { name }) => name,
                    _ => String::new(),
                };
                let meta = ctx.meta(idx);
                let aliased_ty = ctx.lower_declaration_type(idx);
                // Register the resolved alias so later typedef chains
                // (`typedef A B; typedef B C;`) expand recursively.
                ctx.typedefs.insert(name.clone(), aliased_ty.clone());
                module.items.push(Item {
                    meta,
                    item: IrItem::Typedef {
                        name,
                        aliased: Spanned {
                            meta: ctx.meta(idx),
                            ty: aliased_ty,
                        },
                    },
                });
            }
        }

        Ok(module)
    }
}
