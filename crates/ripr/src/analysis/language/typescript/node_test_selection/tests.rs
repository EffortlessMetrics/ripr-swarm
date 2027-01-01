//! Selection table for `node --test` scripts (#17986).

use super::*;

fn says(manifest: &str, file: &str) -> Option<Opinion> {
    opinion(&selection_of_manifest(manifest), file)
}

#[test]
fn default_discovery_leaves_spec_and_tests_directories_out() {
    let manifest = r#"{"scripts":{"test":"node --test"}}"#;
    for file in ["lib/calc.spec.js", "__tests__/calc.js", "tests/calc.js"] {
        assert_eq!(says(manifest, file), Some(Opinion::NotSelected), "{file}");
    }
    for file in [
        "test/calc.js",
        "lib/calc.test.js",
        "lib/calc-test.mjs",
        "lib/calc_test.cjs",
        "lib/test-calc.js",
        "lib/test.js",
        "pkg/test/deep/calc.ts",
    ] {
        assert_eq!(says(manifest, file), Some(Opinion::Selected), "{file}");
    }
    assert_eq!(
        says(manifest, "node_modules/dep/test/calc.js"),
        Some(Opinion::NotSelected)
    );
}

#[test]
fn positionals_select_globs_files_and_directories() {
    let manifest = r#"{"scripts":{"test":"node --test \"test/**/*.test.js\" spec/one.js ./unit"}}"#;
    for file in [
        "test/calc.test.js",
        "test/deep/calc.test.js",
        "spec/one.js",
        "unit/deep/calc.js",
    ] {
        assert_eq!(says(manifest, file), Some(Opinion::Selected), "{file}");
    }
    for file in ["spec/calc.test.js", "test/calc.js", "lib/unit/calc.js"] {
        assert_eq!(says(manifest, file), Some(Opinion::NotSelected), "{file}");
    }
    let flat = r#"{"scripts":{"test":"node --test test/*.test.js"}}"#;
    assert_eq!(says(flat, "test/calc.test.js"), Some(Opinion::Selected));
    assert_eq!(
        says(flat, "test/fixtures/calc.test.js"),
        Some(Opinion::NotSelected)
    );
    let starred_directory = r#"{"scripts":{"test":"node --test packages/*/test"}}"#;
    assert_eq!(
        says(starred_directory, "packages/a/test/calc.js"),
        Some(Opinion::Selected)
    );
}

#[test]
fn filter_flags_do_not_widen_the_selection() {
    let manifest = r#"{"scripts":{"test":"node --test --test-only --test-name-pattern fast --test-skip-pattern=slow"}}"#;
    assert_eq!(
        says(manifest, "lib/calc.spec.js"),
        Some(Opinion::NotSelected)
    );
    assert_eq!(says(manifest, "test/calc.js"), Some(Opinion::Selected));
}

#[test]
fn scripts_this_pass_does_not_read_give_no_opinion() {
    for script in [
        "node --test && node other.js",
        "node --test | tap",
        "NODE_ENV=test node --test",
        "node --test $FILES",
        "node --import tsx --test",
        "node --test 'test/**/*.{js,mjs}'",
        "node --test '!test/skip.js'",
        "node --test ../shared/test",
        "node --test /abs/test",
        "node test/ok.test.js",
        "node --test --test-name-pattern",
        "node --test 'unclosed",
        "npx node --test",
        "jest",
    ] {
        let manifest = serde_json::json!({ "scripts": { "test": script } }).to_string();
        assert_eq!(
            says(&manifest, "lib/calc.spec.js"),
            Some(Opinion::Unknown),
            "{script}"
        );
    }
    let other_script =
        r#"{"scripts":{"test":"node --test","test:spec":"node --test lib/*.spec.js"}}"#;
    assert_eq!(
        says(other_script, "lib/calc.spec.js"),
        Some(Opinion::Unknown)
    );
    let not_text = r#"{"scripts":{"test":1}}"#;
    assert_eq!(says(not_text, "lib/calc.spec.js"), Some(Opinion::Unknown));
    assert_eq!(says("{", "lib/calc.spec.js"), Some(Opinion::Unknown));
}

#[test]
fn a_manifest_without_a_test_script_is_not_weighed() {
    assert_eq!(
        says(r#"{"scripts":{"build":"tsc"}}"#, "lib/calc.spec.js"),
        None
    );
    assert_eq!(says(r#"{"name":"x"}"#, "lib/calc.spec.js"), None);
}

#[test]
fn a_file_another_file_loads_keeps_its_reading() {
    let sources = |entry: &str| -> HashMap<PathBuf, String> {
        [
            (
                PathBuf::from("lib/calc.spec.js"),
                "test('price');".to_string(),
            ),
            (PathBuf::from("test/all.test.js"), entry.to_string()),
        ]
        .into_iter()
        .collect()
    };
    for entry in [
        "require('../lib/calc.spec.js');",
        "import \"../lib/calc.spec\";",
        "await import(`../lib/calc.spec.js`);",
        "require('./../lib/./calc.spec.js');",
    ] {
        assert!(
            super::super::workspace_test_loads::WorkspaceTestLoads::build(&sources(entry))
                .loads("lib/calc.spec.js"),
            "{entry}"
        );
    }
    for entry in [
        "require('../lib/calc');",
        "require('./calc.spec.js');",
        "// see ../lib/calc.spec.js",
        "const name = 'calc.spec.js';",
    ] {
        assert!(
            !super::super::workspace_test_loads::WorkspaceTestLoads::build(&sources(entry))
                .loads("lib/calc.spec.js"),
            "{entry}"
        );
    }
}

#[test]
fn the_limitation_text_is_used_only_for_this_condition() {
    let file = Path::new("lib/calc.spec.js");
    assert!(
        why_not_actionable(file, NOT_SELECTED)
            .is_some_and(|text| text.contains("`lib/calc.spec.js`"))
    );
    assert_eq!(
        why_not_actionable(file, "process.platform === 'win32'"),
        None
    );
}
