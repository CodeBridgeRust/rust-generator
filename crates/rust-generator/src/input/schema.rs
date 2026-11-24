//! JSON Schema loading and validation for AST JSON.
//!
//! Loads the canonical `ast-schema.json` (embedded at compile time) and
//! builds a `jsonschema::JsonSchema7` validator that enforces all structural
//! invariants expressible by pure JSON Schema (Draft 2020-12).

use jsonschema::Validator;

/// Embedded AST schema (ast-schema.json v1.0).
///
/// This is the canonical schema emitted by the c-parser module. All AST JSON
/// must conform to this schema.
const AST_SCHEMA_JSON: &str = include_str!("../ast-schema.json");

/// Returns a validator for the canonical AST schema v1.0.
///
/// Panics if the embedded schema is invalid JSON or not a valid schema.
/// This is safe because the schema is baked into the binary at compile time.
pub fn schema_validator() -> Validator {
    let schema = serde_json::from_str(AST_SCHEMA_JSON).expect("ast-schema.json must be valid JSON");
    Validator::new(&schema).expect("ast-schema.json must be a valid JSON Schema")
}

/// Validate `json` against the AST schema v1.0.
///
/// Returns `Ok(())` if the JSON conforms, `Err` with a human-readable
/// message otherwise.
pub fn validate_schema(json: &str) -> Result<(), String> {
    let validator = schema_validator();
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid JSON: {e}"))?;
    let validation_result = validator.validate(&value);
    if let Err(errors) = validation_result {
        let messages: Vec<String> = errors
            .map(|e| {
                format!(
                    "  - {path}: {detail}",
                    path = e.instance_path,
                    detail = e.instance_path
                )
            })
            .collect();
        Err(format!(
            "Schema validation failed:\n{}",
            messages.join("\n")
        ))
    } else {
        Ok(())
    }
}
