#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::owners_tests::extract_owners;
use super::shared_list::SharedList;
use super::{PythonImport, PythonOwner};
use std::path::Path;

fn import_line(index: usize) -> String {
    format!("import os as alias{index}\n")
}

fn function_block(index: usize) -> String {
    format!(
        "def f{index}(x):\n    if x > {bound}:\n        return x\n    return 0\n\n",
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

fn owner_imports_share_allocation(owners: &[PythonOwner]) -> bool {
    owners
        .iter()
        .map(|owner| &owner.imports as &SharedList<PythonImport>)
        .all(|list| list.same_allocation(&owners[0].imports))
}

#[test]
fn owners_of_one_file_share_one_import_list_allocation() {
    let source = synthetic_module(32, 48);
    let owners = extract_owners(Path::new("m.py"), &source);
    assert!(
        owners.len() > 1,
        "expected multiple owners from synthetic module"
    );
    assert!(
        owner_imports_share_allocation(&owners),
        "each owner should point at the same file import list"
    );
}

#[test]
fn shared_import_list_preserves_resolution_semantics() -> Result<(), String> {
    let source = concat!(
        "import json as j\n",
        "def helper(x):\n",
        "    return j.loads(x)\n",
        "\n",
        "def other(y):\n",
        "    return y\n",
        "\n",
    );
    let owners = extract_owners(Path::new("helpers.py"), source);
    let helper = owners
        .iter()
        .find(|owner| owner.name == "helper")
        .ok_or("missing helper owner")?;
    let other = owners
        .iter()
        .find(|owner| owner.name == "other")
        .ok_or("missing other owner")?;
    if !helper.imports.same_allocation(&other.imports) {
        return Err("owners should share one import allocation".to_string());
    }
    let alias_import = helper
        .imports
        .iter()
        .find(|import| import.alias == "j")
        .ok_or("missing json import")?;
    if alias_import.imported != "json" || alias_import.alias != "j" {
        return Err("unexpected json import spelling".to_string());
    }
    if !alias_import.source_module.is_empty() {
        return Err("plain import should leave source_module empty".to_string());
    }
    Ok(())
}

#[test]
fn many_imports_and_functions_still_record_every_owner() {
    let source = synthetic_module(200, 200);
    let owners = extract_owners(Path::new("large.py"), &source);
    let functions: Vec<_> = owners
        .iter()
        .filter(|owner| owner.name.starts_with('f') && owner.name != "<module>")
        .collect();
    assert_eq!(functions.len(), 200);
    assert!(owner_imports_share_allocation(&owners));
}
