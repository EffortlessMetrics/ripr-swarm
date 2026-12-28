#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::super::source_facts::extract_source_facts;
use super::IMPORTED_BY_ANOTHER_FILE;
use super::dynamic_module_import::modules_mentioned_in_exec;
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
        ["os", "tests.test_items"]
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
fn relative_star_import_uses_import_level() {
    let source = "from .. import *\n";
    let file = Path::new("tests/pkg/sub/test_other.py");
    let facts = extract_source_facts(file, source);
    assert!(facts.module_attribute_writes.iter().any(|write| {
        write.module == "tests.pkg" && write.attribute == IMPORTED_BY_ANOTHER_FILE
    }));
}
