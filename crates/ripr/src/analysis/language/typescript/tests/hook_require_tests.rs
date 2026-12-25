//! #17781: a test-file `let P;` that every write sets to one literal
//! `require()` (the Jest `beforeEach` + `jest.resetModules()` pattern) links
//! `P.check(...)` to the required module's `check`.

use super::*;

const INDEX: &str = "exports.check = function check(v) {\n  if (typeof v === 'string') return 'bad';\n  return null;\n};\n";

fn run(label: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("index.js"), INDEX)?;
    ts_write_file(&root.join("other.js"), INDEX)?;
    ts_write_file(&root.join("__tests__/a-test.js"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("index.js"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: "  if (typeof v === 'string') return 'bad';".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: "  if (typeof v !== 'string') return 'bad';".to_string(),
            new_side_line: 2,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn hook_test(hook_body: &str) -> String {
    format!(
        "let P;\nbeforeEach(() => {{\n{hook_body}\n}});\ntest('rejects numbers', () => {{\n  expect(P.check(1)).toBe('bad');\n}});\n"
    )
}

#[test]
fn a_hook_assigned_require_links_the_module_member_call() -> Result<(), String> {
    for (label, hook_body) in [
        (
            "hook-require-reset",
            "  jest.resetModules();\n  P = require('../index');",
        ),
        ("hook-require-plain", "  P = require('../index');"),
        (
            "hook-require-twice",
            "  P = require('../index');\n  P = require('../index');",
        ),
    ] {
        let finding = run(label, &hook_test(hook_body))?;
        assert_ne!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "rejects numbers"),
            "{label}: {:?}",
            finding.related_tests
        );
    }
    Ok(())
}

#[test]
fn a_binding_written_any_other_way_stays_unlinked() -> Result<(), String> {
    for (label, hook_body) in [
        ("hook-other-module", "  P = require('../other');"),
        (
            "hook-two-modules",
            "  P = require('../index');\n  P = require('../other');",
        ),
        (
            "hook-stub-after",
            "  P = require('../index');\n  P = { check: () => 'bad' };",
        ),
        (
            "hook-dynamic",
            "  const name = '../index';\n  P = require(name);",
        ),
        ("hook-compound", "  P = require('../index');\n  P ||= {};"),
    ] {
        let finding = run(label, &hook_test(hook_body))?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {:?}",
            finding.related_tests
        );
    }
    Ok(())
}

#[test]
fn a_write_that_may_land_on_a_shadowing_binding_stays_unlinked() -> Result<(), String> {
    // Review on #18187: `P = require(...)` inside `setup(P)` writes the
    // parameter, so the top-level `P` the test reads stays undefined.
    for (label, test) in [
        (
            "hook-param-shadow",
            "let P;\nfunction setup(P) {\n  P = require('../index');\n}\nbeforeEach(() => setup());\ntest('rejects numbers', () => {\n  expect(P.check(1)).toBe('bad');\n});\n".to_string(),
        ),
        (
            "hook-arrow-param-shadow",
            "let P;\nbeforeEach((P) => {\n  P = require('../index');\n});\ntest('rejects numbers', () => {\n  expect(P.check(1)).toBe('bad');\n});\n".to_string(),
        ),
        (
            "hook-inner-let",
            hook_test("  let P;\n  P = require('../index');"),
        ),
        (
            "hook-catch-param",
            hook_test("  try { throw 0; } catch (P) { P = require('../index'); }"),
        ),
    ] {
        let finding = run(label, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {:?}",
            finding.related_tests
        );
    }
    Ok(())
}
