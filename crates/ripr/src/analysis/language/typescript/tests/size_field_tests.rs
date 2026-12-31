//! #21511: a field a test-built class declares as `size` or `length` is one
//! field of the instance, not a measure of the whole instance, so a changed
//! call that cannot write it earns no credit from an assertion on it.

use super::*;

const ADDED: [&str; 4] = [
    "    if (this.items.length >= this.max) {",
    "      this.flush();",
    "      return;",
    "    }",
];

/// The `this.flush();` finding of a `Box` whose `add` gains a guarded flush, for
/// a test that adds one item.
fn flush_finding(
    label: &str,
    max: usize,
    member: &str,
    write: &str,
    flush: &str,
    assertion: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let source = format!(
        "export class Box {{\n  items: number[] = [];\n  {member}\n  max = {max};\n  add(n: number) {{\n    this.items.push(n);\n{}\n    {write}\n  }}\n  flush() {{ {flush} }}\n}}\n",
        ADDED.join("\n")
    );
    ts_write_file(&root.join("src/box.ts"), &source)?;
    ts_write_file(
        &root.join("tests/box.test.ts"),
        &format!(
            "import {{ Box }} from '../src/box';\nit('adds', () => {{\n  const box = new Box();\n  box.add(1);\n  {assertion};\n}});\n"
        ),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/box.ts"),
        added_lines: ADDED
            .iter()
            .enumerate()
            .map(|(offset, text)| crate::analysis::diff::ChangedLine {
                line: offset + 7,
                text: (*text).to_string(),
                new_side_line: offset + 7,
            })
            .collect(),
        removed_lines: Vec::new(),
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
        .find(|finding| finding.probe.location.line == 8)
        .ok_or_else(|| format!("{label}: expected a finding on the call"))
}

#[test]
fn a_field_named_size_or_length_is_not_the_whole_instance() -> Result<(), String> {
    for name in ["size", "length"] {
        for (label, member) in [
            ("initialized", format!("{name} = 0;")),
            ("typed", format!("public {name}: number = 0;")),
            ("declared", format!("{name}!: number")),
        ] {
            let finding = flush_finding(
                &format!("measure-field-{name}-{label}"),
                5,
                &member,
                &format!("this.{name} = this.items.length;"),
                "this.items = [];",
                &format!("expect(box.{name}).toBe(1)"),
            )?;
            assert_eq!(
                finding.class,
                ExposureClass::WeaklyExposed,
                "{name} {label}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_flush_that_can_write_the_asserted_state_stays_exposed() -> Result<(), String> {
    let write = "this.size = this.items.length;";
    for (label, member, flush, assertion) in [
        (
            "other-field",
            "size = 0;",
            "this.items = [];",
            "expect(box.items).toEqual([1])",
        ),
        (
            "other-field-length",
            "size = 0;",
            "this.items = [];",
            "expect(box.items.length).toBe(1)",
        ),
        (
            "writes-size",
            "size = 0;",
            "this.size = 0;",
            "expect(box.size).toBe(1)",
        ),
        (
            "writes-size-through-a-helper",
            "size = 0;",
            "this.reset(); } reset() { this.size = 0;",
            "expect(box.size).toBe(1)",
        ),
        (
            "computed-write",
            "size = 0;",
            "const key = 'size'; this[key] = 0;",
            "expect(box.size).toBe(1)",
        ),
        (
            "getter",
            "get size() { return this.items.length; }",
            "this.items = [];",
            "expect(box.size).toBe(1)",
        ),
        (
            "redefined",
            "size = 0;",
            "Object.defineProperty(this, 'size', { value: 0 });",
            "expect(box.size).toBe(1)",
        ),
        (
            "spaced-computed-write",
            "size = 0;",
            "this ['size'] = 0;",
            "expect(box.size).toBe(1)",
        ),
        (
            "returning-constructor-on-a-shared-line",
            "size = 0; constructor() { return this; }",
            "this.items = [];",
            "expect(box.size).toBe(1)",
        ),
        // A measure of another member, read through an index.
        (
            "indexed-member-length",
            "size = 0;\n  length = 0;",
            "this.items = [];",
            "expect(box['items'].length).toBe(1)",
        ),
    ] {
        let write = if label == "getter" { "" } else { write };
        let finding = flush_finding(
            &format!("measure-kept-{label}"),
            1,
            member,
            write,
            flush,
            assertion,
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// Without the call the assertion reads the same value: one item is below a
/// bound of five, so the call never runs, or `add` returns before it writes
/// `size` anyway (#21640).
#[test]
fn a_flush_that_changes_no_asserted_value_is_weakly_exposed() -> Result<(), String> {
    for (label, max, member, flush, assertion) in [
        (
            "items",
            5,
            "size = 0;",
            "this.items = [];",
            "expect(box.items).toEqual([1])",
        ),
        (
            "size",
            5,
            "size = 0;",
            "this.size = 0;",
            "expect(box.size).toBe(1)",
        ),
        (
            "undeclared",
            1,
            "count = 0;",
            "this.items = [];",
            "expect(box.size).toBe(1)",
        ),
    ] {
        let finding = flush_finding(
            &format!("measure-unseen-{label}"),
            max,
            member,
            "this.size = this.items.length;",
            flush,
            assertion,
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}
