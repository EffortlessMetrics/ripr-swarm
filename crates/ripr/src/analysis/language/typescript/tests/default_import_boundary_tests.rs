//! A test that takes the default export under another name
//! (`import mm from "../src/pick"`, `const mm = require("..")`) witnesses the
//! changed boundary like any other import of the function (#23640).

use super::*;

const PICK: &str = "function pick(n) {\n  if (n > 3) {\n    return 1;\n  }\n  return 0;\n}\n";

/// The verdict on `n >= 3` becoming `n > 3` in `src/pick.js`.
fn class_of(label: &str, source: &str, test: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in [
        ("src/pick.js", source),
        ("src/other.js", "export default (n) => 0;\n"),
        ("test/pick.test.js", test),
    ] {
        ts_write_file(&root.join(path), text)?;
    }
    let line = source.lines().position(|line| line.contains("n > 3"));
    let line = line.ok_or_else(|| format!("{label}: no changed line"))? + 1;
    let mut changed = changed_with_lines("src/pick.js", &[(line, "  if (n > 3) {")]);
    changed.removed_lines = vec![crate::analysis::diff::ChangedLine {
        line,
        text: "  if (n >= 3) {".to_string(),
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
fn a_default_import_under_another_name_witnesses_the_boundary() -> Result<(), String> {
    let esm = format!("export default {PICK}");
    let commonjs = format!("{PICK}module.exports = pick;\n");
    let run =
        |import: &str, body: &str| format!("{import}\ntest(\"few\", () => {{\n  {body}\n}});\n");
    let other = "import mm from \"../src/pick\";";
    let require = "const mm = require(\"../src/pick\");";
    let exact = "expect(mm(3)).toBe(0);";
    #[rustfmt::skip] // one row per line
    let rows = [
        ("default-other", &esm, other, exact, true),
        ("default-as", &esm, "import { default as mm } from \"../src/pick\";", exact, true),
        ("default-local", &esm, other, "const few = mm(3);\n  expect(few).toBe(0);", true),
        ("default-require", &commonjs, require, exact, true),
        ("default-require-assert", &commonjs, "const assert = require(\"assert\");\nconst mm = require(\"../src/pick\");", "assert.strictEqual(mm(3), 0);", true),
        // Another input gives the same answer on both versions.
        ("default-off-boundary", &esm, other, "expect(mm(9)).toBe(1);", false),
        ("default-shadowed", &esm, other, "const mm = (n) => 0;\n  expect(mm(3)).toBe(0);", false),
        ("default-parameter", &esm, other, "mm(9);\n  [(n) => 0].forEach((mm) => expect(mm(3)).toBe(0));", false),
        ("default-elsewhere", &esm, "import mm from \"../src/other\";\nimport pick from \"../src/pick\";", "pick(9);\n  expect(mm(3)).toBe(0);", false),
        ("default-weak", &esm, other, "expect(mm(3)).toBeDefined();", false),
    ];
    for (label, source, import, body, expected) in rows {
        let class = class_of(label, source, &run(import, body))?;
        assert_eq!(
            class == ExposureClass::Exposed,
            expected,
            "{label}: {class:?}"
        );
    }
    Ok(())
}
