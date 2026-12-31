//! A changed field write in a function that returns nothing (#23392).

use super::*;

const QUEUE: &str = "export class Q {\n  waiting = new Set<{ gone?: boolean }>();\n  size = 0;\n  add(): number {\n    this.waiting.add({});\n    this.size++;\n    return this.size;\n  }\n  clear(): void {\n    for (const task of this.waiting) {\n      task.gone = true;\n    }\n    this.size = 0;\n  }\n}\n";

/// The verdict on `new_line` of `source`, which was `old_line`.
fn class_of(
    label: &str,
    source: &str,
    (old_line, new_line): (&str, &str),
    body: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.ts"), source)?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ Q }} from \"../src/lib\";\nimport {{ emptied }} from \"./data\";\nconst run = (use: (q: Q) => unknown) => {{\n  const q = new Q();\n  q.add();\n  use(q);\n  return {{ n: q.size, all: [...q.waiting] }};\n}};\ntest(\"clears\", () => {{\n  {body}\n}});\n"
    );
    ts_write_file(&root.join("tests/lib.test.ts"), &test)?;
    let line = source.lines().position(|text| text == new_line);
    let line = line.ok_or_else(|| format!("{label}: changed line absent"))? + 1;
    let changed = |text: &str| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/lib.ts"),
            added_lines: vec![changed(new_line)],
            removed_lines: vec![changed(old_line)],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_call_that_returns_nothing_shows_no_field_it_wrote() -> Result<(), String> {
    let edit = ("      task.gone = false;", "      task.gone = true;");
    for (label, body) in [
        (
            "void-callback",
            "expect(run((q) => { q.clear(); }).n).toBe(0);",
        ),
        (
            "void-result",
            "const q = new Q();\n  q.add();\n  expect(q.clear()).toBe(undefined);",
        ),
        (
            "void-comma",
            "const q = new Q();\n  q.add();\n  expect((q.clear(), q.size)).toBe(0);",
        ),
    ] {
        let class = class_of(label, QUEUE, edit, body)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{label}");
    }
    // The test file names the field, or takes the expected value from another.
    for (label, body) in [
        (
            "void-named",
            "expect(run((q) => { q.clear(); })).toEqual({ n: 0, all: [{ gone: true }] });",
        ),
        (
            "void-imported",
            "expect(run((q) => { q.clear(); })).toEqual(emptied);",
        ),
    ] {
        let class = class_of(label, QUEUE, edit, body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    // The function hands the object back, or the write is to its own object.
    let returned = QUEUE
        .replace("clear(): void", "clear()")
        .replace("    this.size = 0;\n", "    return [...this.waiting];\n");
    let own = ("    this.size = 1;", "    this.size = 0;");
    let nested = "expect(run((q) => { q.clear(); }).n).toBe(0);";
    for (label, source, edit) in [
        ("void-returned", returned.as_str(), edit),
        ("void-own", QUEUE, own),
    ] {
        let class = class_of(label, source, edit, nested)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
