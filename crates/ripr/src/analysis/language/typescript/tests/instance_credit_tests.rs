//! A test of an instance method earns credit when its equality holds on the
//! changed version alone (#21435, #21436). An object that others may write to,
//! or a test that the package's own command does not run as read, earns none.

use super::*;

const VITEST: &str =
    r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"3.2.4"}}"#;

/// The class of `size() {` with `>= 1` changed to `>= 2`; `members` stand
/// before it.
fn class_with(members: &str) -> String {
    format!(
        "export class Box {{\n  {members}\n  size(): string {{\n    return this.items.length >= 2 ? 'big' : 'small';\n  }}\n}}\n"
    )
}

fn verdict(label: &str, files: &[(&str, &str)]) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let source = files
        .iter()
        .find(|(path, _)| *path == "src/box.ts")
        .map(|(_, text)| *text)
        .ok_or("no owner file")?;
    let (at, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(">= 2"))
        .ok_or("no changed line")?;
    let line = |text: String| crate::analysis::diff::ChangedLine {
        line: at + 1,
        text,
        new_side_line: at + 1,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/box.ts"),
        added_lines: vec![line(text.to_string())],
        removed_lines: vec![line(text.replace(">= 2", ">= 1"))],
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
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

fn of_a_test(label: &str, class: &str, around: &str, body: &str) -> Result<ExposureClass, String> {
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ Box }} from '../src/box';\n{around}\nit('sizes', () => {{\n  {body}\n}});\n"
    );
    let files = [
        ("package.json", VITEST),
        ("src/box.ts", class),
        ("test/box.test.ts", &test),
    ];
    verdict(label, &files)
}

const ITEMS: &str = "items: number[];\n  constructor() { this.items = [1]; }";
const SEES: &str = "const box = new Box(); expect(box.size()).toBe('small');";

#[test]
fn an_equality_on_an_instance_method_notices_the_edit() -> Result<(), String> {
    let plain = "constructor(private n: number) {}\n  other() { return this.n; }";
    let plain = class_with(plain).replace("this.items.length", "this.n");
    let adds = "items: number[] = [];\n  add(n: number) { this.items.push(n); }";
    let passes_through =
        "items = [1];\n  sum() { let s = 0; for (const i of this.items) s += i; return s; }";
    for (label, class, body) in [
        (
            "instance-inline",
            plain.clone(),
            "expect(new Box(1).size()).toBe('small');",
        ),
        (
            "instance-local",
            plain,
            "const box = new Box(1); expect(box.size()).toBe('small');",
        ),
        ("instance-array-field", class_with(ITEMS), SEES),
        (
            "instance-written-by-a-method",
            class_with(adds),
            "const box = new Box(); box.add(4); expect(box.size()).toBe('small');",
        ),
        (
            "instance-field-gone-through",
            class_with(passes_through),
            SEES,
        ),
        // The test calls another method, which calls the changed one (#21401).
        (
            "instance-changed-method-behind-another",
            class_with(&format!(
                "{ITEMS}\n  label() {{ return `${{this.size()}}!`; }}"
            )),
            "const box = new Box(); expect(box.label()).toBe('small!');",
        ),
    ] {
        assert_eq!(
            of_a_test(label, &class, "", body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

/// Every one of these tests passes on both versions in Vitest.
#[test]
fn an_object_whose_array_others_can_write_earns_nothing() -> Result<(), String> {
    let with = |method: &str| class_with(&format!("{ITEMS}\n  {method}"));
    let given = class_with("constructor(public items: number[]) {}");
    for (label, class, around, body) in [
        (
            "handed-out",
            with("all() { return this.items; }"),
            "",
            "const box = new Box(); const l = box.all(); l.pop(); expect(box.size()).toBe('small');",
        ),
        (
            "handed-out-sorted",
            with("all() { return this.items.sort(); }"),
            "",
            "const box = new Box(); box.all().pop(); expect(box.size()).toBe('small');",
        ),
        (
            "handed-out-destructured",
            with("all() { const { items } = this; return items; }"),
            "",
            "const box = new Box(); box.all().pop(); expect(box.size()).toBe('small');",
        ),
        (
            "handed-out-assigned",
            with("reset() { return (this.items = [1]); }"),
            "",
            "const box = new Box(); box.reset().pop(); expect(box.size()).toBe('small');",
        ),
        (
            "handed-to-a-callback",
            with("each(f: any) { this.items.forEach(f); }"),
            "const empty = (n: number, i: number, all: number[]) => { all.length = 0; };",
            "const box = new Box(); box.each(empty); expect(box.size()).toBe('small');",
        ),
        (
            "written-by-the-test",
            class_with(ITEMS),
            "",
            "const box = new Box(); box.items.pop(); expect(box.size()).toBe('small');",
        ),
        (
            "given-by-the-test",
            given,
            "",
            "const xs = [1]; const box = new Box(xs); xs.pop(); expect(box.size()).toBe('small');",
        ),
        (
            "shared-by-two-tests",
            with("drop() { this.items.pop(); }"),
            "const box = new Box();\nit('drops', () => { box.drop(); });",
            "expect(box.size()).toBe('small');",
        ),
    ] {
        assert_ne!(
            of_a_test(label, &class, around, body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

/// The setup puts another `size` on the class, or the command runs another
/// file, so the test passes on both versions.
#[test]
fn a_test_the_package_runs_in_another_way_earns_nothing() -> Result<(), String> {
    let class = class_with(ITEMS);
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ Box }} from '../src/box';\nit('sizes', () => {{\n  {SEES}\n}});\n"
    );
    for (label, script, expected) in [
        ("runs-it", "vitest run test/box.test.ts", true),
        ("runs-another-file", "vitest run test/other.test.ts", false),
        (
            "runs-another-config",
            "vitest run --config ./custom.ts",
            false,
        ),
    ] {
        let manifest = VITEST.replace("vitest run", script);
        let files = [
            ("package.json", manifest.as_str()),
            ("src/box.ts", &class),
            ("test/box.test.ts", &test),
        ];
        assert_eq!(
            verdict(label, &files)? == ExposureClass::Exposed,
            expected,
            "{label}"
        );
    }
    Ok(())
}
