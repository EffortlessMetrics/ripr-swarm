//! An exported module value read by code of ANOTHER module (#12950): a test
//! calls `greet` (module `b`), which puts `GREETING`, imported from module
//! `a`, into its result. Changing `GREETING` read `no_static_path` though the
//! test runs the reader. The reader is now a closure entry across the import:
//! the test relates and the change reads `static_unknown`, never `exposed` or
//! `weakly_exposed`.
//!
//! Every negative differs from a relating twin by the one element it names.

use super::*;

const A: &str = "export const GREETING = \"hello\";\n";
const A_LINE: &str = "export const GREETING = \"hello\";";
const B: &str = "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  return `${GREETING}, ${name}`;\n}\n";
const TEST: &str = "import { expect, test } from \"vitest\";\nimport { greet } from \"../src/b\";\ntest(\"greets\", () => {\n  expect(greet(\"bob\")).toBe(\"hello, bob\");\n});\n";

type Files<'a> = Vec<(&'a str, String)>;

fn files(reader: &str) -> Files<'static> {
    vec![
        ("src/a.ts", A.to_string()),
        ("src/b.ts", reader.to_string()),
        ("tests/b.test.ts", TEST.to_string()),
    ]
}

fn with(mut files: Files<'static>, path: &'static str, source: String) -> Files<'static> {
    match files.iter_mut().find(|(name, _)| *name == path) {
        Some(file) => file.1 = source,
        None => files.push((path, source)),
    }
    files
}

fn finding(label: &str, files: &Files<'_>, line: &str, owner: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/a.ts", &[(1, line)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let suffix = format!("::{owner}");
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|candidate| candidate.0.ends_with(&suffix))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner}`"))
}

fn assert_unknown(label: &str, files: &Files<'_>) -> Result<(), String> {
    let finding = finding(label, files, A_LINE, "GREETING")?;
    assert!(
        !finding.related_tests.is_empty(),
        "{label}: the reader's test relates"
    );
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{label}: {:?}",
        finding.missing
    );
    Ok(())
}

fn assert_unreached(label: &str, files: &Files<'_>) -> Result<(), String> {
    let finding = finding(label, files, A_LINE, "GREETING")?;
    assert!(finding.related_tests.is_empty(), "{label}");
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

#[test]
fn a_tested_reader_in_another_module_reads_unknown_whatever_the_oracle() -> Result<(), String> {
    for (label, body) in [
        ("template", "  return `${GREETING}, ${name}`;"),
        (
            "comparison",
            "  return name === GREETING ? \"same\" : name;",
        ),
        (
            "callback",
            "  return [name].map((n) => GREETING + n).join();",
        ),
    ] {
        let reader = B.replace("  return `${GREETING}, ${name}`;", body);
        assert_unknown(label, &files(&reader))?;
    }
    assert_unknown(
        "default-parameter",
        &files(
            "import { GREETING } from \"./a\";\nexport const greet = (name: string, word = GREETING) => word + name;\n",
        ),
    )?;
    let weak = TEST.replace(".toBe(\"hello, bob\")", ".toContain(\"bob\")");
    assert_unknown("weak-oracle", &with(files(B), "tests/b.test.ts", weak))
}

#[test]
fn a_renamed_import_a_barrel_and_a_private_helper_relate() -> Result<(), String> {
    assert_unknown(
        "renamed",
        &files(
            &B.replace("{ GREETING }", "{ GREETING as WORD }")
                .replace("${GREETING}", "${WORD}"),
        ),
    )?;
    assert_unknown(
        "barrel",
        &with(
            files(&B.replace("./a", "./index")),
            "src/index.ts",
            "export * from \"./a\";\n".to_string(),
        ),
    )?;
    assert_unknown(
        "helper",
        &files(
            "import { GREETING } from \"./a\";\nfunction word(): string {\n  return GREETING;\n}\nexport function greet(name: string): string {\n  return word() + name;\n}\n",
        ),
    )
}

#[test]
fn a_method_of_an_exported_class_reads_the_value() -> Result<(), String> {
    let reader = "import { GREETING } from \"./a\";\nexport class Greeter {\n  greet(name: string): string {\n    return `${GREETING}, ${name}`;\n  }\n  plain(name: string): string {\n    return name;\n  }\n}\n";
    let test = TEST
        .replace("{ greet }", "{ Greeter }")
        .replace("greet(\"bob\")", "new Greeter().greet(\"bob\")");
    assert_unknown(
        "method",
        &with(files(reader), "tests/b.test.ts", test.clone()),
    )?;
    assert_unreached(
        "other-method",
        &with(
            files(reader),
            "tests/b.test.ts",
            test.replace(".greet(", ".plain("),
        ),
    )
}

#[test]
fn a_reader_the_test_does_not_run_relates_nothing() -> Result<(), String> {
    for (label, reader) in [
        (
            "other-export",
            "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  return name;\n}\nexport function shout(): string {\n  return GREETING;\n}\n",
        ),
        (
            "shadowed",
            "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  const GREETING = \"local\";\n  return GREETING + name;\n}\n",
        ),
        (
            "type-only-mention",
            "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  const word: typeof GREETING | string = name;\n  return word;\n}\n",
        ),
        (
            "text-mention",
            "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  // GREETING\n  return \"GREETING\" + name;\n}\n",
        ),
        (
            "other-module",
            "import { GREETING } from \"./c\";\nexport function greet(name: string): string {\n  return GREETING + name;\n}\n",
        ),
    ] {
        assert_unreached(
            label,
            &with(
                files(reader),
                "src/c.ts",
                "export const GREETING = \"other\";\n".to_string(),
            ),
        )?;
    }
    Ok(())
}

#[test]
fn a_test_that_replaces_a_module_on_the_path_relates_nothing() -> Result<(), String> {
    for (label, module) in [("mock-value", "../src/a"), ("mock-reader", "../src/b")] {
        let mocked = TEST.replace(
            "test(\"greets",
            &format!("vi.mock(\"{module}\");\ntest(\"greets"),
        );
        assert_unreached(label, &with(files(B), "tests/b.test.ts", mocked))?;
    }
    Ok(())
}

#[test]
fn an_imported_function_passed_as_a_value_keeps_its_reading() -> Result<(), String> {
    // The rule is for values. A function handed on, never bare-called, stays
    // with the cross-module call rule, which relates no test (#21293).
    let source = "export const GREETING = (name: string) => name + \"!\";\n";
    let reader = "import { GREETING } from \"./a\";\nexport function greet(name: string): string {\n  return run(GREETING, name);\n}\n";
    let finding = finding(
        "function-value",
        &with(files(reader), "src/a.ts", source.to_string()),
        source.trim_end(),
        "GREETING",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn many_readers_past_the_limit_are_disclosed() -> Result<(), String> {
    let mut reader = String::from("import { GREETING } from \"./a\";\n");
    for index in 0..40 {
        reader.push_str(&format!(
            "export function greet{index}(): string {{\n  return GREETING;\n}}\n"
        ));
    }
    let finding = finding("fan-in", &files(&reader), A_LINE, "GREETING")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("import and read `GREETING`")),
        "{:?}",
        finding.missing
    );
    Ok(())
}
