//! A class method with TypeScript overload signatures, reached through an
//! exported factory receiver (`const b = box(1); b.andThen(...)`; #18442,
//! neverthrow `ResultAsync.andThen`). A bodiless signature defines nothing at
//! runtime, so it is no owner; as one it made the implementation a duplicate
//! name that instance-factory receivers refuse, and the implementation read
//! `no_static_path`.

use super::*;

const BOX: &str = "export class Box<T> {\n  constructor(readonly value: T) {}\n  andThen<U>(f: (t: T) => Box<U>): Box<U>;\n  andThen<U>(f: (t: T) => U): Box<U>;\n  andThen(f: any): any {\n    const next = f(this.value);\n    return next instanceof Box ? next : new Box(next);\n  }\n}\nexport function box<T>(value: T): Box<T> {\n  return new Box(value);\n}\n";
const RETURN_LINE: usize = 7;
const TEST: &str = "import { it, expect } from 'vitest';\nimport { box } from '../src/box';\n\nit('chains', () => {\n  const b = box(1);\n  expect(b.andThen((x: number) => x + 1).value).toBe(2);\n});\n";

fn and_then_finding(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    and_then_finding_at(label, source, test, RETURN_LINE)
}

fn and_then_finding_at(
    label: &str,
    source: &str,
    test: &str,
    line_number: usize,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/box.ts"), source)?;
    ts_write_file(&root.join("tests/box.test.ts"), test)?;
    let line = source
        .lines()
        .nth(line_number - 1)
        .ok_or_else(|| format!("{label}: no line {line_number}"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/box.ts", &[(line_number, line)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::andThen"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `andThen`"))
}

fn method_owner_lines(source: &str) -> Vec<(usize, usize)> {
    extract_owners(Path::new("src/box.ts"), source)
        .into_iter()
        .filter(|owner| owner.name == "andThen")
        .map(|owner| (owner.start_line, owner.end_line))
        .collect()
}

#[test]
fn overload_signatures_are_no_owners() {
    // Only the implementation (lines 5-8) is an owner.
    assert_eq!(method_owner_lines(BOX), [(5, 8)]);
    let abstract_class = "export abstract class Shape {\n  abstract area(): number;\n  twice(): number {\n    return this.area() * 2;\n  }\n}\n";
    let names: Vec<String> = extract_owners(Path::new("src/shape.ts"), abstract_class)
        .into_iter()
        .map(|owner| owner.name)
        .collect();
    assert_eq!(names, ["twice"]);
}

#[test]
fn a_factory_receiver_relates_the_overloaded_implementation() -> Result<(), String> {
    let finding = and_then_finding("overload-factory", BOX, TEST)?;
    assert_eq!(finding.related_tests.len(), 1, "{:?}", finding.missing);
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    // The same shape without signatures reads the same: the signatures no
    // longer change the reading.
    let plain = BOX
        .replace("  andThen<U>(f: (t: T) => Box<U>): Box<U>;\n", "")
        .replace("  andThen<U>(f: (t: T) => U): Box<U>;\n", "");
    let without = and_then_finding_at("overload-plain", &plain, TEST, RETURN_LINE - 2)?;
    assert_eq!(finding.class, without.class);
    Ok(())
}

#[test]
fn a_test_that_never_calls_the_method_relates_nothing() -> Result<(), String> {
    let other = TEST.replace(
        "expect(b.andThen((x: number) => x + 1).value).toBe(2);",
        "expect(b.value).toBe(1);",
    );
    let finding = and_then_finding("overload-uncalled", BOX, &other)?;
    assert!(
        finding.related_tests.is_empty(),
        "{:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

fn factory_entries(source: &str) -> Vec<Vec<String>> {
    extract_owners(Path::new("src/box.ts"), source)
        .into_iter()
        .filter(|owner| owner.name == "andThen")
        .map(|owner| {
            owner
                .module_entries
                .into_iter()
                .filter(|entry| entry.instance_factory)
                .map(|entry| entry.name)
                .collect()
        })
        .collect()
}

#[test]
fn only_the_live_one_of_two_bodied_members_gets_the_factory() {
    // The overloaded implementation carries the `box` factory entry.
    assert_eq!(factory_entries(BOX), [vec!["box".to_string()]]);
    // Two implementations (legal in JavaScript, the last one wins): the
    // earlier body is overwritten (rule 26) and gets no factory entry, while
    // the live one keeps it. Signatures, unlike an overwritten body, are not
    // owners at all.
    let duplicated = BOX.replace(
        "  andThen<U>(f: (t: T) => Box<U>): Box<U>;\n  andThen<U>(f: (t: T) => U): Box<U>;\n",
        "  andThen(f: any): any {\n    return f;\n  }\n",
    );
    assert_eq!(
        factory_entries(&duplicated),
        [Vec::new(), vec!["box".to_string()]]
    );
}
