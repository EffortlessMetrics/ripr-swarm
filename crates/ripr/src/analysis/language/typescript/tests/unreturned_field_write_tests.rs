//! A changed field write in a function that returns nothing (#23392).

use super::*;

const QUEUE: &str = "export class Q {\n  waiting = new Set<{ gone?: boolean }>();\n  size = 0;\n  add(): number {\n    this.waiting.add({});\n    this.size++;\n    return this.size;\n  }\n  clear(): void {\n    for (const task of this.waiting) {\n      task.gone = true;\n    }\n    this.size = 0;\n  }\n}\n";

/// The verdict on `new_line` of `source`, which was `old_line`.
fn class_of(
    label: &str,
    source: &str,
    edit: (&str, &str),
    body: &str,
) -> Result<ExposureClass, String> {
    class_beside(label, source, edit, body, &[])
}

/// [`class_of`] with more files in the project.
fn class_beside(
    label: &str,
    source: &str,
    (old_line, new_line): (&str, &str),
    body: &str,
    files: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    ts_write_file(&root.join("src/lib.ts"), source)?;
    let data = if body.contains("emptied") {
        "import { emptied } from \"./data\";\n"
    } else {
        ""
    };
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ Q }} from \"../src/lib\";\n{data}test(\"clears\", () => {{\n  {body}\n}});\n"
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
            "const q = new Q();\n  q.add();\n  expect((q.clear(), [...q.waiting])).toEqual([{ gone: true }]);",
        ),
        (
            "void-imported",
            "const q = new Q();\n  q.add();\n  expect((q.clear(), q.size)).toEqual(emptied);",
        ),
    ] {
        let class = class_of(label, QUEUE, edit, body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    // Other code of the module reads the field, or hands the object on whole.
    let pending = "expect((q.clear(), q.pending())).toBe(0);";
    let body = format!("const q = new Q();\n  q.add();\n  {pending}");
    for (label, reads) in [
        (
            "void-filtered",
            "[...this.waiting].filter((job) => !job.gone).length",
        ),
        (
            "void-destructured",
            "[...this.waiting].filter(({ gone }) => !gone).length",
        ),
        (
            "void-computed",
            "[...this.waiting].filter((job) => !job[\"gone\"]).length",
        ),
        (
            "void-spread",
            "[...this.waiting].map((job) => ({ ...job })).length",
        ),
    ] {
        let source = QUEUE.replace(
            "  clear(): void {",
            &format!("  pending(): number {{\n    return {reads};\n  }}\n  clear(): void {{"),
        );
        let class = class_of(label, &source, edit, &body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    let counted = QUEUE.replace(
        "  clear(): void {",
        "  pending(): number {\n    return this.waiting.size;\n  }\n  clear(): void {",
    );
    let class = class_of("void-counted", &counted, edit, &body)?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "void-counted");
    // The function hands the object back, or the write is to its own object.
    let returned = QUEUE
        .replace("clear(): void", "clear()")
        .replace("    this.size = 0;\n", "    return [...this.waiting];\n");
    let own = ("    this.size = 1;", "    this.size = 0;");
    let size = "const q = new Q();\n  q.add();\n  expect((q.clear(), q.size)).toBe(0);";
    for (label, source, edit) in [
        ("void-returned", returned.as_str(), edit),
        ("void-own", QUEUE, own),
    ] {
        let class = class_of(label, source, edit, size)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// The changed file loads the code that reads the field (review of #23401).
#[test]
fn a_loaded_module_may_read_the_field() -> Result<(), String> {
    let edit = ("      task.gone = false;", "      task.gone = true;");
    let body = "const q = new Q();\n  q.add();\n  expect((q.clear(), q.pending())).toBe(0);";
    let pending = |import: &str, reads: &str| {
        let method =
            format!("  pending(): number {{\n    return {reads};\n  }}\n  clear(): void {{");
        format!("{import}{}", QUEUE.replace("  clear(): void {", &method))
    };
    let reader = "export const left = (all: Iterable<{ gone?: boolean }>): number => [...all].filter((job) => !job.gone).length;\n";
    let counter = "export const left = (all: Set<unknown>): number => all.size;\n";
    let manifest = "{ \"dependencies\": { \"lodash\": \"^4.0.0\" } }";
    let helper = pending("import { left } from \"./count\";\n", "left(this.waiting)");
    let alias = pending("import { left } from \"#count\";\n", "left(this.waiting)");
    let package = pending("import { size } from \"lodash\";\n", "size(this.waiting)");
    let typed = pending("import type { Job } from \"./job\";\n", "this.waiting.size");
    for (label, source, files, expected) in [
        (
            "void-reader",
            &helper,
            vec![("src/count.ts", reader)],
            ExposureClass::Exposed,
        ),
        (
            "void-reader-behind",
            &helper,
            vec![
                ("src/count.ts", "export { left } from \"./all\";\n"),
                ("src/all.ts", reader),
            ],
            ExposureClass::Exposed,
        ),
        (
            "void-counter",
            &helper,
            vec![("src/count.ts", counter)],
            ExposureClass::WeaklyExposed,
        ),
        (
            "void-alias",
            &alias,
            vec![("src/count.ts", reader)],
            ExposureClass::Exposed,
        ),
        (
            "void-package",
            &package,
            vec![("package.json", manifest)],
            ExposureClass::WeaklyExposed,
        ),
        (
            "void-type",
            &typed,
            vec![("src/job.ts", "export type Job = { gone?: boolean };\n")],
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let class = class_beside(label, source, edit, body, &files)?;
        assert_eq!(class, expected, "{label}");
    }
    Ok(())
}
