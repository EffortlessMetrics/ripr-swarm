#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::WorkspaceTestLoads;
use std::collections::HashMap;
use std::path::PathBuf;

fn loads(target: &str, files: &[(&str, &str)]) -> bool {
    let sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(path, text)| (PathBuf::from(*path), (*text).to_string()))
        .collect();
    WorkspaceTestLoads::build(&sources).loads(target)
}

#[test]
fn relative_and_template_imports_keep_credit() {
    let target = "lib/calc.spec.js";
    for entry in [
        "require('../lib/calc.spec.js');",
        "import \"../lib/calc.spec\";",
        "await import(`../lib/calc.spec.js`);",
        "require('./../lib/./calc.spec.js');",
    ] {
        let files = [(target, "test('price');"), ("test/all.test.js", entry)];
        assert!(loads(target, &files), "{entry}");
    }
    for entry in [
        "require('../lib/calc');",
        "require('./calc.spec.js');",
        "const name = 'calc.spec.js';",
    ] {
        let files = [(target, "test('price');"), ("test/all.test.js", entry)];
        assert!(!loads(target, &files), "{entry}");
    }
}

#[test]
fn a_comment_apostrophe_does_not_break_the_import_on_the_same_line() {
    let target = "test/parts/m.test.ts";
    let loader = "/* it's all here */ import './parts/m.test';\n";
    let files = [
        (target, "it(\"x\", () => {});\n"),
        ("test/index.test.ts", loader),
    ];
    assert!(loads(target, &files));
}

#[test]
fn import_meta_glob_and_directory_index_keep_credit() {
    let glob_target = "test/parts/m.test.ts";
    let files = [
        (glob_target, "it(\"x\", () => {});\n"),
        (
            "test/index.test.ts",
            "import.meta.glob(\"./parts/*.test.ts\", { eager: true });\n",
        ),
    ];
    assert!(loads(glob_target, &files));
    let index_target = "test/__tests__/index.ts";
    let index_files = [
        (index_target, "it(\"x\", () => {});\n"),
        ("test/entry.test.ts", "import \"./__tests__\";\n"),
    ];
    assert!(loads(index_target, &index_files));
}

#[test]
fn alias_like_imports_keep_credit() {
    let alias_target = "test/parts/m.test.ts";
    let alias_files = [
        (alias_target, "it(\"x\", () => {});\n"),
        ("test/index.test.ts", "import \"@parts/m.test\";\n"),
    ];
    assert!(loads(alias_target, &alias_files));
}

#[test]
fn same_basename_alias_does_not_credit_an_unrelated_path() {
    let files = [
        ("test/legacy/price.test.ts", "it(\"legacy\", () => {});\n"),
        ("test/index.test.ts", "import \"@suite/unit/price.test\";\n"),
        ("test/suite/unit/price.test.ts", "it(\"unit\", () => {});\n"),
    ];
    assert!(loads("test/suite/unit/price.test.ts", &files));
    assert!(!loads("test/legacy/price.test.ts", &files));
}

#[test]
fn vite_setup_files_are_not_indexed_in_workspace_loads() {
    let target = "test/m.test.ts";
    let files = [
        (target, "it(\"x\", () => {});\n"),
        (
            "vite.config.ts",
            "export default { test: { setupFiles: [\"test/m.test.ts\"] } };\n",
        ),
        ("package.json", r#"{"scripts":{"test":"node --test"}}"#),
    ];
    assert!(!loads(target, &files));
}

#[test]
fn non_ascii_relative_imports_keep_credit() {
    let target = "lib/café.spec.cjs";
    let files = [
        (target, "test('café');\n"),
        ("test/all.test.js", "require('../lib/café.spec.cjs');\n"),
    ];
    assert!(loads(target, &files));
}

#[test]
fn bare_package_import_does_not_credit_an_unrelated_same_stem_file() {
    let files = [
        ("src/vitest.ts", "export const helper = 1;\n"),
        (
            "test/run.test.ts",
            "import { it } from \"vitest\";\nit(\"x\", () => {});\n",
        ),
    ];
    assert!(!loads("src/vitest.ts", &files));
}

#[test]
fn commented_out_import_meta_glob_does_not_credit() {
    let target = "test/parts/m.test.ts";
    let files = [
        (target, "it(\"x\", () => {});\n"),
        (
            "test/index.test.ts",
            "// import.meta.glob(\"./parts/*.test.ts\");\n",
        ),
    ];
    assert!(!loads(target, &files));
}

#[test]
fn build_stays_fast_on_a_large_workspace_with_bare_package_imports() {
    use std::time::{Duration, Instant};

    let mut sources = HashMap::new();
    for index in 0..2_000 {
        let path = format!("packages/pkg{index}/src/module.ts");
        sources.insert(PathBuf::from(path), "export const v = 1;\n".to_string());
    }
    sources.insert(
        PathBuf::from("test/index.test.ts"),
        "import \"vitest\";\nimport \"react\";\n".to_string(),
    );
    let started = Instant::now();
    WorkspaceTestLoads::build(&sources);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "workspace loader summary took {:?}",
        started.elapsed()
    );
}
