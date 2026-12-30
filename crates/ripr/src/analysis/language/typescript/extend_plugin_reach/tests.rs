//! #20491: default-export plugins installed via `extend(plugin, Cls)` at file level.

#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::related_tests::{
    ReExportIndex, import_source_matches_owner, related_test_candidates,
};
use super::super::relation_index::RelationIndex;
use super::super::tests_extract::extract_tests;
use super::super::types::TypeScriptOwner;
use super::{
    default_export_installed_by_test, default_import_passed_as_call_argument,
    prototype_methods_installed_by_default_export, receiver_calls_member,
};
use crate::domain::OwnerKind;
use std::path::{Path, PathBuf};

const PLUGIN_BODY: &str = "(option, Cls) => {\n  Cls.prototype.between = function (a, b, i) {\n    i = i || '()'\n    return i === '()' ? this.v > a && this.v < b : this.v >= a && this.v <= b\n  }\n}\n";

const TEST_FILE: &str = "import between from '../src/plugin/between'\nimport { extend } from '../src/extend'\nimport { test, expect } from 'vitest'\n\nclass Box { constructor(v) { this.v = v } }\nextend(between, Box)\ntest('between is exclusive by default', () => {\n  expect(new Box(1).between(1, 3)).toBe(false)\n})\n";

fn default_plugin_owner() -> TypeScriptOwner {
    TypeScriptOwner {
        name: "default".to_string(),
        file: PathBuf::from("src/plugin/between.js"),
        start_line: 1,
        end_line: 6,
        owner_kind: OwnerKind::ArrowFunction,
        class_name: None,
        decorated: false,
        exported_as_default: true,
        imports: Vec::new().into(),
        method_kind: super::super::types::TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        params: Vec::new(),
        arity: Some(2),
        source_text: Some(format!("export default {PLUGIN_BODY}")),
    }
}

#[test]
fn prototype_methods_parsed_from_default_export_plugin() {
    let methods = prototype_methods_installed_by_default_export(PLUGIN_BODY);
    assert_eq!(methods, vec!["between".to_string()]);
}

#[test]
fn file_level_extend_passes_default_import_as_argument() {
    let masked = concat!(
        "import between from                        \n",
        "import { extend } from                \n",
        "import { test, expect } from         \n",
        "\n",
        "class Box { constructor(v) { this.v = v } }\n",
        "extend(between, Box)\n",
        "test(                                 , () => {\n",
        "  expect(new Box(1).between(1, 3)).toBe(false)\n",
        "})\n"
    );
    assert!(default_import_passed_as_call_argument(masked, "between"));
    assert!(!default_import_passed_as_call_argument(masked, "extend"));
}

#[test]
fn test_body_observes_prototype_method_installed_by_plugin() {
    let body = "expect(new Box(1).between(1, 3)).toBe(false)";
    assert!(receiver_calls_member(body, "between"));
    assert!(!receiver_calls_member(body, "extend"));
}

#[test]
fn extract_tests_and_relate_extend_installed_default_plugin() {
    let path = Path::new("tests/between.test.js");
    let tests = extract_tests(path, TEST_FILE);
    assert_eq!(tests.len(), 1, "expected one extracted test, got {tests:?}");
    let test = &tests[0];
    assert!(
        !test.masked_file_text.is_empty(),
        "masked_file_text must be populated by extract_tests"
    );
    let owner = default_plugin_owner();
    let root = Path::new(".");
    let between_import = test
        .imports_in_file
        .iter()
        .find(|import| import.imported.as_deref() == Some("default") && import.local == "between");
    assert!(
        between_import.is_some(),
        "expected default import of between; imports: {:?}",
        test.imports_in_file
    );
    if let Some(import) = between_import {
        assert!(import_source_matches_owner(
            import,
            &test.file,
            &owner,
            None,
            Some(root),
        ));
        assert!(default_export_installed_by_test(
            test,
            &owner,
            None,
            Some(root)
        ));
        let candidates = related_test_candidates(
            &owner,
            &tests,
            Some(root),
            &ReExportIndex::empty(),
            None,
            &RelationIndex::build(&tests, &ReExportIndex::empty()),
        );
        assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
        assert_eq!(candidates[0].test.name, tests[0].name);
    }
}
