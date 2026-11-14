//! CLI entry point for `rust-generator`.
//!
//! MVP: accepts an AST JSON file on stdin and prints generated Rust to stdout.

use rust_generator::{create_generator, GenerateInput, GeneratorConfig};
use std::io::{self, Read};
use std::process;

fn main() {
    // Read AST JSON from stdin.
    let mut input = String::new();
    if let Err(e) = io::stdin().read_to_string(&mut input) {
        eprintln!("Failed to read stdin: {e}");
        process::exit(1);
    }

    let config = GeneratorConfig::default();
    let generator = create_generator(config.clone());

    let result = match generator.generate(GenerateInput {
        ast_json: &input,
        config: config.clone(),
    }) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Generation failed: {e}");
            process::exit(1);
        }
    };

    // Print generated code to stdout.
    println!("{}", result.code);

    // Print diagnostics to stderr (if any).
    for diag in &result.diagnostics {
        eprintln!("{}: {}", diag.code, diag.message);
    }
}
