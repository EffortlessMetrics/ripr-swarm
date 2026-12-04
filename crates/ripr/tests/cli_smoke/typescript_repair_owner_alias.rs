use super::{run_command, workspace_root};
use serde_json::Value;
use std::fs;

#[test]
fn repair_preserves_test_scope_owner_identity() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = workspace_root().join("fixtures/typescript_vitest_wrapped_owner_call_boundary");
    let root = tempfile::tempdir()?;
    let root = root.path();
    for file in ["package.json", "ripr.toml"] {
        fs::copy(fixture.join("input").join(file), root.join(file))?;
    }
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    for (from, to) in [
        ("input/src/price.ts", "src/price.ts"),
        ("diff.patch", "diff.patch"),
    ] {
        let text = fs::read_to_string(fixture.join(from))?;
        fs::write(
            root.join(to),
            text.replace("total: number)", "total: number, tier?: number)"),
        )?;
    }
    for (import, helper, expression, expected) in [
        (
            "discount as d",
            "const discount = (value: number) => value;",
            "d(90, discount(100))",
            None,
        ),
        (
            "discount as d",
            "const helpers = { d: Math.round };",
            "d(90, helpers.d(100))",
            Some("expect(d(100, helpers.d(100))).toBe(expected)"),
        ),
        (
            "discount as d",
            "const helpers = { round: Math.round };",
            "d(90, helpers.round(100))",
            Some("expect(d(100, helpers.round(100))).toBe(expected)"),
        ),
        ("discount as d", "", "d(90, d(100))", None),
        (
            "discount",
            "",
            "discount(90)",
            Some("expect(discount(100)).toBe(expected)"),
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\n{helper}\nit('checks price', () => {{\n  expect({expression}).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, expression, expected)?;
    }
    for (setup, expected) in [
        ("const { discount } = helpers;", None),
        ("const { round: discount } = helpers;", None),
        ("", Some("expect(discount(100)).toBe(expected)")),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ discount, discount as d }} from '../src/price';\nconst helpers = {{ discount: Math.round, round: Math.round }};\nit('checks price', () => {{\n  {setup}\n  d(90);\n  expect(discount(90)).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, setup, expected)?;
    }
    for (name, production) in [("discount", "d"), ("d", "discount")] {
        for keyword in ["const", "let", "var"] {
            let binding = format!("{keyword} {name} = Math.round;");
            let outside = format!("{{ {binding} }} {production}(90); expect({name}(90)).toBe(90);");
            let inside = format!("{production}(90); {{ {binding} expect({name}(90)).toBe(90); }}");
            let before = format!("{production}(90); expect({name}(90)).toBe(90); {{ {binding} }}");
            let nested = format!(
                "function sibling() {{ {binding} }} {production}(90); expect({name}(90)).toBe(90);"
            );
            let inner_free =
                format!("{{ {production}(90); expect({name}(90)).toBe(90); }} {{ {binding} }}");
            for (body, shadowed) in [
                (outside, keyword == "var"),
                (inside, true),
                (before, keyword == "var"),
                (nested, false),
                (inner_free, keyword == "var"),
            ] {
                check_scope_body(root, name, &body, shadowed)?;
            }
        }
        for keyword in ["const", "let", "var"] {
            for trivia in [" ", "/* local */", "\n", "// local\n"] {
                for (setup, shadowed) in [
                    (format!("{keyword}{trivia}{name} = Math.round;"), true),
                    (
                        format!(
                            "{keyword} helper ={trivia}async function {name}(v: number) {{ return v; }};"
                        ),
                        false,
                    ),
                ] {
                    check_declaration_case(root, name, production, &setup, shadowed)?;
                }
            }
        }
        for (declaration, shadowed) in [
            ("type NAME = number;", false),
            ("interface NAME { x: number }", false),
            ("enum NAME { x }", true),
            ("class NAME {}", true),
            ("function NAME(value: number) { return value; }", true),
            ("function NAME<T>(value: T): T { return value; }", true),
            ("async function NAME(value: number) { return value; }", true),
            ("function* NAME(value: number) { yield value; }", true),
            (
                "async function /* note */ * NAME<T>(value: T) { yield value; }",
                true,
            ),
            ("function\n NAME(value: number) { return value; }", true),
            (
                "const helper = function NAME<T>(value: T) { return value; };",
                false,
            ),
            ("", false),
        ] {
            check_declaration_case(
                root,
                name,
                production,
                &declaration.replace("NAME", name),
                shadowed,
            )?;
        }
    }
    for (import, name) in [("discount", "discount"), ("discount as d", "d")] {
        for (before, after, valid) in [
            ("const Tier = 2;", "", true),
            ("const Tier = 2; {", "}", true),
            ("{ const Tier = 2;", "}", true),
            ("{ const Tier = 2; }", "", false),
            ("", "", false),
            ("", "const Tier = 2;", false),
            ("const Tier = 2; {", "const Tier = 3; }", false),
        ] {
            let body = format!("{before} expect({name}(90, Tier)).toBe(90); {after}");
            fs::write(
                root.join("test/price.test.ts"),
                format!(
                    "import {{ it, expect }} from 'vitest';\nimport {{ {import} }} from '../src/price';\nimport type {{ Tier }} from '../src/types';\nit('checks price', () => {{\n  {body}\n}});\n"
                ),
            )?;
            let expected = format!("expect({name}(100, Tier)).toBe(expected)");
            assert_repair(root, &body, valid.then_some(expected.as_str()))?;
        }
    }
    for (imports, production, selected) in [
        (
            "import { discount, type discount as d } from '../src/price';",
            "discount",
            "d",
        ),
        (
            "import { discount as d } from '../src/price';\nimport type { discount } from '../src/price';",
            "d",
            "discount",
        ),
    ] {
        fs::write(
            root.join("test/price.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\n{imports}\nit('checks price', () => {{\n  {production}(90);\n  expect({selected}(90)).toBe(90);\n}});\n"
            ),
        )?;
        assert_repair(root, imports, None)?;
    }
    Ok(())
}

fn check_declaration_case(
    root: &std::path::Path,
    name: &str,
    production: &str,
    setup: &str,
    shadowed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    check_scope_body(
        root,
        name,
        &format!("{setup}\n  {production}(90);\n  expect({name}(90)).toBe(90);"),
        shadowed,
    )
}

fn check_scope_body(
    root: &std::path::Path,
    name: &str,
    body: &str,
    shadowed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let expected = format!("expect({name}(100)).toBe(expected)");
    fs::write(
        root.join("test/price.test.ts"),
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ discount, discount as d }} from '../src/price';\nit('checks price', () => {{\n  {body}\n}});\n"
        ),
    )?;
    assert_repair(root, body, (!shadowed).then_some(expected.as_str()))
}

#[test]
fn typeof_repair_uses_the_import_alias_and_ignores_property_names()
-> Result<(), Box<dyn std::error::Error>> {
    let fixtures = workspace_root().join("fixtures");
    let fixture = fixtures.join("typescript_typeof_kind_gap");
    let root = tempfile::tempdir()?;
    let root = root.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("tests"))?;
    fs::copy(
        fixtures.join("typescript_vitest_wrapped_owner_call_boundary/input/package.json"),
        root.join("package.json"),
    )?;
    for (from, to) in [
        ("input/src/utils.ts", "src/utils.ts"),
        ("input/ripr.toml", "ripr.toml"),
        ("diff.patch", "diff.patch"),
    ] {
        fs::copy(fixture.join(from), root.join(to))?;
    }
    for expression in ["d(42)", "d(helpers.d(42))", "d(helpers.round(42))"] {
        fs::write(
            root.join("tests/utils.test.ts"),
            format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ resolveValue as d }} from '../src/utils';\nconst resolveValue = (n: number) => n;\nconst helpers = {{ d: Math.round, round: Math.round }};\nit('checks', () => {{\n  expect({expression}).toBe(42);\n}});\n"
            ),
        )?;
        assert_repair(
            root,
            expression,
            Some("expect(d(/* an object value, e.g. {} */)).toBe(expected)"),
        )?;
    }
    Ok(())
}

fn assert_repair(
    root: &std::path::Path,
    expression: &str,
    expected: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let check = |format| {
        run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(root),
            &[
                "check",
                "--root",
                ".",
                "--diff",
                "diff.patch",
                "--format",
                format,
            ],
        )
    };
    let json = check("json")?;
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let report: Value = serde_json::from_slice(&json.stdout)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding["classification"], "weakly_exposed", "{expression}");
    assert_eq!(
        finding["preview_actionability"]["repair_packet_ready"],
        expected.is_some(),
        "{expression}"
    );
    let human = check("human-full")?;
    assert!(
        human.status.success(),
        "{}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human = String::from_utf8(human.stdout)?;
    assert!(!human.contains("expect(resolveValue(/*"), "{human}");
    if let Some(shape) = expected {
        assert_eq!(
            finding["typescript_repair_packet"]["assertion_shape"],
            shape
        );
        assert!(human.contains(shape), "{human}");
    } else {
        assert!(finding["typescript_repair_packet"].is_null(), "{finding}");
        assert!(!human.contains(".toBe(expected)"), "{human}");
    }
    Ok(())
}
