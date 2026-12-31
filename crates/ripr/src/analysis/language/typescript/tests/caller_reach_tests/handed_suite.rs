//! A test file hands the changed function to a suite it imports (#23476).

use super::*;

const SUITE: &str = "import { expect, test } from \"vitest\";\nexport default function (impl) {\n  test(\"adds\", () => {\n    expect(impl(1)).toBe(2);\n  });\n}\n";
const IMPORT: &str = "import { width } from \"../src/width\";\n";

fn handed(label: &str, test: &str, suite: &str, more: &[(&str, &str)]) -> Result<Finding, String> {
    let mut files = vec![
        ("src/width.ts", CHANGED),
        ("test/width.test.ts", test),
        ("test/suites/adds.js", suite),
    ];
    files.extend(more);
    finding(label, "src/width.ts", &files)
}

#[test]
fn a_function_handed_to_an_imported_suite_is_not_called_unreached() -> Result<(), String> {
    let named = SUITE.replace("export default function (", "export function adds(");
    let options = named.replace("(impl)", "({ impl })");
    let suites = [(
        "test/suites/index.js",
        "export { default as adds } from \"./adds\";\n",
    )];
    let barrel = [("src/index.ts", "export * from \"./width\";\n")];
    for (label, test, suite, more) in [
        ("default", format!("import adds from \"./suites/adds\";\n{IMPORT}adds(width);\n"), SUITE, &[][..]),
        ("named", format!("import {{ adds }} from \"./suites/adds\";\n{IMPORT}adds(width);\n"), named.as_str(), &[]),
        ("namespace", format!("import * as suites from \"./suites/adds\";\n{IMPORT}suites.adds(width);\n"), named.as_str(), &[]),
        ("describe", format!("import {{ describe }} from \"vitest\";\nimport adds from \"./suites/adds\";\n{IMPORT}describe(\"width\", () => {{\n  adds(width);\n}});\n"), SUITE, &[]),
        ("suite barrel", format!("import * as suites from \"./suites\";\n{IMPORT}suites.adds(width);\n"), SUITE, &suites[..]),
        ("options", format!("import {{ adds }} from \"./suites/adds\";\n{IMPORT}adds({{ impl: width }});\n"), options.as_str(), &[]),
        ("called", format!("import adds from \"./suites/adds\";\n{IMPORT}adds({{ made: width(1) }});\n"), SUITE, &[]),
        ("wrapped", format!("import adds from \"./suites/adds\";\n{IMPORT}adds(() => width(1));\n"), SUITE, &[]),
        ("variable", format!("import adds from \"./suites/adds\";\n{IMPORT}const made = width(1);\nadds({{ made }});\n"), SUITE, &[]),
        ("package", format!("import adds from \"width-test-suite\";\n{IMPORT}adds(width);\n"), "", &[]),
        ("barrel", "import adds from \"./suites/adds\";\nimport { width } from \"../src\";\nadds(width);\n".to_string(), SUITE, &barrel[..]),
    ] {
        let finding = handed(label, &test, suite, more)?;
        assert_eq!(finding.class, UNKNOWN, "{label}: {:?}", finding.missing);
        assert!(finding.related_tests.is_empty(), "{label}");
        assert!(
            finding.missing.iter().any(|line| line.contains("adds(width)") || line.contains("suites.adds(width)")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_call_that_hands_no_suite_the_function_keeps_the_gap() -> Result<(), String> {
    let helper = "export default function (impl) {\n  return impl;\n}\n";
    for (label, test, suite) in [
        (
            "other",
            format!(
                "import adds from \"./suites/adds\";\n{IMPORT}adds((n) => n + 1, typeof width);\n"
            ),
            SUITE,
        ),
        (
            "other variable",
            format!(
                "import adds from \"./suites/adds\";\n{IMPORT}const made = String(1);\nconst kind = typeof width;\nadds({{ made, kind }} as {{ kind: typeof width }});\n"
            ),
            SUITE,
        ),
        (
            "no checks",
            format!("import adds from \"./suites/adds\";\n{IMPORT}adds(width);\n"),
            helper,
        ),
        (
            "package",
            format!("import bench from \"bench\";\n{IMPORT}bench(width);\n"),
            "",
        ),
        // tape under the name of a suite is the runner, and this test is skipped.
        (
            "runner",
            format!(
                "import suite from \"tape\";\n{IMPORT}suite.skip(\"adds\", (t) => {{\n  t.equal(width(1), 2);\n}});\n"
            ),
            "",
        ),
        (
            "skipped",
            format!("import adds from \"./suites/adds\";\n{IMPORT}adds.skip(width);\n"),
            SUITE,
        ),
        (
            "not imported",
            "import adds from \"./suites/adds\";\nconst width = (n) => n + 1;\nadds(width);\n"
                .to_string(),
            SUITE,
        ),
    ] {
        let finding = handed(label, &test, suite, &[])?;
        assert_eq!(finding.class, GAP, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// dset: `merge` is a helper of the `dset` that the suites take.
#[test]
fn a_helper_of_the_handed_function_is_not_called_unreached() -> Result<(), String> {
    let source = format!(
        "{}export const twice = (n: number) => width(width(n));\nexport const apart = (n: number) => n;\n",
        CHANGED.replace("export function", "function")
    );
    for (name, class) in [("twice", UNKNOWN), ("apart", GAP)] {
        let test = format!(
            "import adds from \"./suites/adds\";\nimport {{ {name} }} from \"../src/width\";\nadds({name});\n"
        );
        let files = [
            ("src/width.ts", source.as_str()),
            ("test/width.test.ts", test.as_str()),
            ("test/suites/adds.js", SUITE),
        ];
        let finding = finding(name, "src/width.ts", &files)?;
        assert_eq!(finding.class, class, "{name}: {:?}", finding.missing);
    }
    Ok(())
}
