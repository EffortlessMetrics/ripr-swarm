//! A test that imports the changed function under another name while its own
//! name stands for another function (#23649).

use super::*;

const PICK: &str =
    "export function pick(n) {\n  if (n > 3) {\n    return 1;\n  }\n  return 0;\n}\n";

/// The verdict on `old` becoming `new` in `src/pick.js`.
fn class_of(label: &str, (old, new): (&str, &str), test: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in [
        ("src/pick.js", PICK),
        (
            "src/other.js",
            "export const pick = (n) => (n > 3 ? 1 : 0);\n",
        ),
        (
            "src/through.js",
            "import { pick as own } from \"./pick\";\nexport const pick = (n) => own(n);\n",
        ),
        ("src/index.js", "export { pick } from \"./pick\";\n"),
        (
            "src/mid.js",
            "import { pick } from \"./index\";\nexport const go = (n) => pick(n);\n",
        ),
        (
            "src/outer.js",
            "import { go } from \"./mid\";\nexport function pick(n) {\n  return go(n);\n}\n",
        ),
        (
            "package.json",
            "{\"name\":\"r\",\"devDependencies\":{\"jest\":\"29\",\"lodash\":\"4\"}}\n",
        ),
        ("test/pick.test.js", test),
    ] {
        ts_write_file(&root.join(path), text)?;
    }
    let line = PICK.lines().position(|line| line == new);
    let line = line.ok_or_else(|| format!("{label}: no changed line"))? + 1;
    let mut changed = changed_with_lines("src/pick.js", &[(line, new)]);
    changed.removed_lines = vec![crate::analysis::diff::ChangedLine {
        line,
        text: old.to_string(),
        new_side_line: line,
    }];
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn an_assertion_on_another_function_of_the_name_earns_nothing() -> Result<(), String> {
    let boundary = ("  if (n >= 3) {", "  if (n > 3) {");
    let value = ("    return 2;", "    return 1;");
    let rival = "import { pick } from \"../src/other\";";
    let limit = "expect(pick(3)).toBe(0);";
    let above = "expect(pick(4)).toBe(1);";
    #[rustfmt::skip] // one row per line
    let rows = [
        ("rival-boundary", boundary, rival, limit, false),
        ("rival-value", value, rival, above, false),
        ("rival-package", value, "import { pick } from \"lodash\";", above, false),
        ("rival-local", value, "const pick = (n) => 1;", above, false),
        ("rival-function", boundary, "function pick(n) {\n  return 0;\n}", limit, false),
        // The changed function itself is checked too.
        ("rival-and-own", boundary, rival, "expect(mm(3)).toBe(0);\n  expect(pick(3)).toBe(0);", true),
        ("rival-own-value", value, rival, "expect(mm(4)).toBe(1);\n  expect(pick(4)).toBe(1);", true),
        // The name leads to the changed function after all.
        ("rival-none-barrel", boundary, "import { pick } from \"../src/index\";", limit, true),
        ("rival-none-same", boundary, "import { pick } from \"../src/pick\";", limit, true),
        ("rival-none-module", value, "import { pick } from \"../src/through\";", above, true),
        ("rival-none-third", boundary, "import { pick } from \"../src/outer\";", limit, true),
        ("rival-none-third-local", value, "import { go } from \"../src/mid\";\nconst pick = (n) => go(n);", above, true),
        ("rival-none-local", value, "const pick = (n) => mm(n);", above, true),
    ];
    for (label, change, second, body, expected) in rows {
        let test = format!(
            "import {{ pick as mm }} from \"../src/pick\";\n{second}\ntest(\"few\", () => {{\n  mm(9);\n  {body}\n}});\n"
        );
        let class = class_of(label, change, &test)?;
        assert_eq!(
            class == ExposureClass::Exposed,
            expected,
            "{label}: {class:?}"
        );
    }
    Ok(())
}
