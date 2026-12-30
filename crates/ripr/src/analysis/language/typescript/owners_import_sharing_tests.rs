#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::owners::{extract_owners, owners_from_program};
use super::{Parser, Shared, TypeScriptImport, TypeScriptOwner, source_type_for};
use oxc_allocator::Allocator;
use std::path::Path;

fn import_line(index: usize) -> String {
    format!("import {{ value{index} }} from \"./dep{index}\";\n")
}

fn function_block(index: usize) -> String {
    format!(
        "export function f{index}(x: number): number {{\n  if (x > {bound}) {{ return x; }}\n  return 0;\n}}\n",
        bound = index + 3
    )
}

fn synthetic_module(import_count: usize, function_count: usize) -> String {
    let mut source = String::new();
    for index in 0..import_count {
        source.push_str(&import_line(index));
    }
    for index in 0..function_count {
        source.push_str(&function_block(index));
    }
    source
}

fn owners_share_import_allocation(owners: &[TypeScriptOwner]) -> bool {
    owners
        .iter()
        .all(|owner| owner.imports.same_list(&owners[0].imports))
}

#[test]
fn owners_of_one_file_share_one_import_list_allocation() {
    let source = synthetic_module(32, 48);
    let owners = extract_owners(Path::new("src/m.ts"), &source);
    assert!(
        owners.len() > 1,
        "expected multiple owners from synthetic module"
    );
    assert!(
        owners_share_import_allocation(&owners),
        "each owner should point at the same file import list"
    );
}

#[test]
fn shared_import_list_preserves_resolution_semantics() -> Result<(), String> {
    let source = concat!(
        "import { stringify } from \"node:querystring\";\n",
        "export function helper(value: string): string {\n",
        "  return stringify({ value });\n",
        "}\n",
        "export function other(value: number): number {\n",
        "  return value;\n",
        "}\n",
    );
    let owners = extract_owners(Path::new("src/helpers.ts"), source);
    let helper = owners
        .iter()
        .find(|owner| owner.name == "helper")
        .ok_or("missing helper owner")?;
    let other = owners
        .iter()
        .find(|owner| owner.name == "other")
        .ok_or("missing other owner")?;
    if !helper.imports.same_list(&other.imports) {
        return Err("owners should share one import allocation".to_string());
    }
    let parse_import = helper
        .imports
        .iter()
        .find(|import| import.local == "stringify")
        .ok_or("missing stringify import")?;
    if parse_import.source != "node:querystring" {
        return Err("unexpected import source module".to_string());
    }
    if parse_import.imported.as_deref() != Some("stringify") {
        return Err("unexpected imported binding".to_string());
    }
    Ok(())
}

#[test]
fn owners_from_program_shares_imports_without_per_owner_copy() {
    let source = synthetic_module(120, 120);
    let file = Path::new("src/large.ts");
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, &source, source_type_for(file)).parse();
    assert!(ret.errors.is_empty(), "synthetic module should parse");
    let (owners, _) = owners_from_program(&ret.program, file, &source);
    let function_owners: Vec<_> = owners
        .iter()
        .filter(|owner| owner.name.starts_with('f'))
        .collect();
    assert_eq!(function_owners.len(), 120);
    assert!(owners_share_import_allocation(&owners));
    let expected: Shared<TypeScriptImport> = owners[0].imports.clone();
    assert!(
        owners
            .iter()
            .all(|owner| owner.imports.same_list(&expected))
    );
}
