//! A test file whose tests check only through a helper (#23070).

use super::*;

const LIB: &str = "export function width(n: number): number {\n  return n + 1;\n}\n\nexport const other = (n: number) => n;\n";
const CHECK: &str = "function check(n: number, want: number) {\n  const got = width(n);\n  expect(got).toBe(want);\n}\n";
const CALL: &str = "it(\"a\", () => {\n  check(1, 2);\n});\n";

/// The class of the changed `return` of `width`, and the first sentence of
/// the finding.
fn read(label: &str, test: &str, helpers: &str) -> Result<(ExposureClass, String), String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/width.ts"), LIB)?;
    ts_write_file(&root.join("test/helpers.ts"), helpers)?;
    let test = format!(
        "import {{ describe, expect, it }} from \"vitest\";\nimport {{ other, width }} from \"../src/width\";\n{test}"
    );
    ts_write_file(&root.join("test/width.test.ts"), &test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/width.ts",
            &[(2, "  return n + 1;")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?.findings.into_iter().next();
    let finding = finding.ok_or_else(|| format!("{label}: expected a finding"))?;
    let said = finding.missing.first().cloned().unwrap_or_default();
    Ok((finding.class, said))
}

#[test]
fn a_file_that_checks_only_through_its_own_helper_is_named() -> Result<(), String> {
    let call = |text: &str| format!("it(\"a\", async () => {{\n  {text}\n}});\n");
    for (label, test) in [
        ("helper-two-statements", format!("{CHECK}{CALL}")),
        (
            "helper-async",
            format!(
                "async function check(n: number, want: number) {{\n  expect(await width(n)).toBe(want);\n}}\n{}",
                call("await check(1, 2);")
            ),
        ),
        (
            "helper-default",
            format!(
                "function check(n: number, want = 2) {{\n  expect(width(n)).toBe(want);\n}}\n{}",
                call("check(1);")
            ),
        ),
        (
            "helper-destructured",
            format!(
                "function check({{ n, want }}: any) {{\n  expect(width(n)).toBe(want);\n}}\n{}",
                call("check({ n: 1, want: 2 });")
            ),
        ),
        (
            "helper-loop",
            format!(
                "{CHECK}{}",
                call("for (const n of [1, 2]) check(n, n + 1);")
            ),
        ),
    ] {
        let (class, said) = read(label, &test, "")?;
        assert_eq!(class, ExposureClass::StaticUnknown, "{label}: {said}");
        let names = "`test/width.test.ts` uses `check`, whose code leads to it";
        assert!(said.contains(names), "{label}: {said}");
    }
    Ok(())
}

#[test]
fn a_file_that_hands_the_result_to_a_shared_check_is_named() -> Result<(), String> {
    let helpers = "import { expect } from \"vitest\";\nexport function same(got: number, want: number) {\n  expect(got).toBe(want);\n}\n";
    let test =
        "import { same } from \"./helpers\";\nit(\"a\", () => {\n  same(width(1), 2);\n});\n";
    let (class, said) = read("helper-shared", test, helpers)?;
    assert_ne!(class, ExposureClass::Exposed, "{said}");
    assert_ne!(class, ExposureClass::NoStaticPath, "{said}");
    Ok(())
}

#[test]
fn a_file_whose_tests_check_nothing_of_the_function_keeps_the_gap() -> Result<(), String> {
    for (label, test) in [
        (
            "helper-uncalled",
            format!("{CHECK}it(\"a\", () => {{\n  other(1);\n}});\n"),
        ),
        (
            "helper-other-function",
            format!(
                "function check(n: number) {{\n  const got = other(n);\n  expect(got).toBe(n);\n}}\n{CALL}"
            ),
        ),
        (
            "helper-skipped",
            format!("{CHECK}it.skip(\"a\", () => {{\n  check(1, 2);\n}});\n"),
        ),
        (
            "helper-is-the-test",
            format!(
                "function run() {{\n  const unused = () => {{ expect(width(1)).toBe(2); }};\n}}\n{}",
                "it(\"a\", run);\n"
            ),
        ),
        (
            "helper-asserts-nothing",
            format!(
                "const run = async (n: number) => {{\n  width(n);\n}};\n// expect(\n{}",
                CALL.replace("check(1, 2)", "run(1)")
            ),
        ),
    ] {
        let (class, said) = read(label, &test, "")?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{label}: {said}");
    }
    // A helper ripr reads as a call of the function (#21528) is reach without
    // a check, in every way of writing it: the gap stays and nothing is
    // credited.
    for (label, head) in [
        ("helper-reaches-function", "function run(n: number)"),
        ("helper-reaches-arrow", "const run = (n: number) =>"),
    ] {
        let test = format!(
            "{head} {{\n  width(n);\n}}\n// expect(\n{}",
            CALL.replace("check(1, 2)", "run(1)")
        );
        let (class, said) = read(label, &test, "")?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{label}: {said}");
    }
    Ok(())
}
