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
    }
    Ok(())
}
