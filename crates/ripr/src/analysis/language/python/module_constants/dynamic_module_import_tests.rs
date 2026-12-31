#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::super::source_facts::extract_source_facts;
use super::{
    IMPORTED_BY_ANOTHER_FILE, IMPORTED_BY_LITERAL_PREFIX, STAR_IMPORTED_BY_ANOTHER_FILE,
    dynamic_module_import::{literal_module_prefix, modules_mentioned_in_exec},
};
use rustpython_parser::ast::Expr;
use std::path::Path;

#[test]
fn exec_import_text_splits_statements_and_import_lists() {
    assert_eq!(
        modules_mentioned_in_exec(
            "import tests.test_items; tests.test_items.client.__init__(None)"
        ),
        ["tests.test_items"]
    );
    assert_eq!(
        modules_mentioned_in_exec("import os, tests.test_items as t"),
        ["os", "tests.test_items"]
    );
    assert_eq!(
        modules_mentioned_in_exec(
            "import os; from tests.test_items import client; client.__init__(None)"
        ),
        [
            "client",
            "os",
            "tests.test_items",
            "tests.test_items.client"
        ]
    );
}

#[test]
fn exec_from_import_records_submodule_names() {
    assert_eq!(
        modules_mentioned_in_exec("from tests import test_items"),
        ["test_items", "tests", "tests.test_items"]
    );
}

#[test]
fn exec_ignores_import_like_text_inside_string_literals() {
    assert_eq!(
        modules_mentioned_in_exec("message = \"\"\"\nimport tests.test_items\n\"\"\"\n"),
        Vec::<String>::new()
    );
}

#[test]
fn importlib_module_alias_reaches_import_module_calls() {
    let source = "import importlib as il\n\nil.import_module(\"tests.test_items\")\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(writes.iter().any(|write| {
        write.module == "tests.test_items" && write.attribute == IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn importlib_alias_assignment_reaches_import_module_calls() {
    let source =
        "import importlib as il\n\nim_call = il.import_module\nim_call(\"tests.test_items\")\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(writes.iter().any(|write| {
        write.module == "tests.test_items" && write.attribute == IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn function_local_import_module_alias_reaches_dynamic_import() {
    let source = "import importlib\n\n\ndef load():\n    from importlib import import_module as im_call\n    im_call(\"tests.test_items\")\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(writes.iter().any(|write| {
        write.module == "tests.test_items" && write.attribute == IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn literal_rebinding_after_import_call_keeps_earlier_target() {
    let source = "import importlib\n\ntarget = \"tests.test_items\"\nimportlib.import_module(target)\ntarget = \"os\"\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(
        writes
            .iter()
            .any(|write| write.module == "tests.test_items")
    );
    assert!(
        !writes.iter().any(|write| write.module == "os"),
        "later rebinding must not rewrite an earlier dynamic import"
    );
}

#[test]
fn relative_dynamic_import_resolves_package_anchor() {
    let source =
        "import importlib\n\nimportlib.import_module(\".sub.test_items\", package=\"tests\")\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(writes.iter().any(|write| {
        write.module == "tests.sub.test_items" && write.attribute == IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn relative_star_import_uses_import_level() {
    let source = "from .. import *\n";
    let file = Path::new("tests/pkg/sub/test_other.py");
    let facts = extract_source_facts(file, source);
    assert!(facts.module_attribute_writes.iter().any(|write| {
        write.module == "tests.pkg" && write.attribute == STAR_IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn init_py_relative_star_import_resolves_to_its_package() {
    let source = "from . import *\n";
    let file = Path::new("tests/pkg/__init__.py");
    let facts = extract_source_facts(file, source);
    assert!(facts.module_attribute_writes.iter().any(|write| {
        write.module == "tests.pkg" && write.attribute == STAR_IMPORTED_BY_ANOTHER_FILE
    }));
}

#[test]
fn literal_module_prefix_reads_concat_and_fstring_starts() -> Result<(), String> {
    let parse = |source: &str| -> Result<Expr, String> {
        let module = super::super::source_facts::parse_module_result(
            std::path::Path::new("prefix.py"),
            &format!("VALUE = {source}\n"),
        )?;
        let stmt = match module {
            rustpython_parser::ast::Mod::Module(module) => module
                .body
                .into_iter()
                .next()
                .ok_or_else(|| "expected one statement".to_string())?,
            _ => return Err("expected module".to_string()),
        };
        match stmt {
            rustpython_parser::ast::Stmt::Assign(assign) => Ok(assign.value.as_ref().clone()),
            _ => Err("assignment expression".to_string()),
        }
    };
    assert_eq!(
        literal_module_prefix(&parse("\"tests.\" + name")?),
        Some("tests.".to_string())
    );
    assert_eq!(
        literal_module_prefix(&parse("f\"tests.{name}\"")?),
        Some("tests.".to_string())
    );
    assert_eq!(
        literal_module_prefix(&parse("\"tests.{}\".format(name)")?),
        Some("tests.".to_string())
    );
    assert_eq!(
        literal_module_prefix(&parse("\"tests.test_%s\" % name")?),
        Some("tests.test_".to_string())
    );
    assert_eq!(
        literal_module_prefix(&parse("\"tests.test_\" + name")?),
        Some("tests.test_".to_string())
    );
    assert_eq!(
        literal_module_prefix(&parse("f\"shop.{name}\"")?),
        Some("shop.".to_string())
    );
    assert_eq!(literal_module_prefix(&parse("name")?), None);
    assert_eq!(literal_module_prefix(&parse("\"tests.test_items\"")?), None);
    Ok(())
}

#[test]
fn partial_literal_import_module_prefix_records_reach() {
    let source = "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(\"tests.\" + f)\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(writes.iter().any(|write| {
        write.module == "tests." && write.attribute == IMPORTED_BY_LITERAL_PREFIX
    }));
    assert!(
        !writes
            .iter()
            .any(|write| write.module == "tests.test_items"),
        "non-literal tail must not invent an exact module path"
    );
}

#[test]
fn shop_fstring_prefix_does_not_mark_tests_tree() {
    let source = "import importlib\n\nimportlib.import_module(f\"shop.{plugin}\")\n";
    let writes = extract_source_facts(Path::new("shop/router.py"), source).module_attribute_writes;
    assert!(writes.iter().all(|write| write.module != "tests"));
}

#[test]
fn plain_package_import_does_not_star_expand_submodules() {
    let source = "import tests\n";
    let writes =
        extract_source_facts(Path::new("tests/conftest.py"), source).module_attribute_writes;
    assert!(
        writes.iter().any(|write| {
            write.module == "tests" && write.attribute == IMPORTED_BY_ANOTHER_FILE
        })
    );
    assert!(
        !writes
            .iter()
            .any(|write| write.attribute == STAR_IMPORTED_BY_ANOTHER_FILE),
        "plain import must not use the star-import marker"
    );
}
