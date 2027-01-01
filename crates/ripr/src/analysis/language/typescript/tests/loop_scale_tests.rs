//! #20152 case 1: a loop body that scales each element (`t += x * 2`)
//! runs under `sum([0])`, but `0 * 2 === 0 * 3`, so the exact assertion
//! cannot tell the edit apart. The finding reads `weakly_exposed`; an
//! array whose scaled elements sum differently keeps `exposed`.
#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

const SUM: &str = "export function sum(xs: number[]): number {\n  let t = 0;\n  for (const x of xs) {\n    t += x * 3;\n  }\n  return t;\n}\n";

fn finding_at(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("test/m.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    t += x * 3;".to_string(),
            new_side_line: 4,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    t += x * 2;".to_string(),
            new_side_line: 4,
        }],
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
        .find(|finding| finding.probe.location.line == 4)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn test_with(calls: &[&str]) -> String {
    let mut body = String::new();
    for call in calls {
        body.push_str(&format!("  {call}\n"));
    }
    format!(
        "import {{ it, expect }} from \"vitest\";\nimport {{ sum }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}}});\n"
    )
}

#[test]
fn a_zero_only_loop_input_withdraws_exposed() -> Result<(), String> {
    for (label, call) in [
        ("loop-scale-zero", "expect(sum([0])).toBe(0);"),
        ("loop-scale-trailing", "expect(sum([0, ])).toBe(0);"),
        ("loop-scale-cancel", "expect(sum([1, -1])).toBe(0);"),
    ] {
        let finding = finding_at(label, SUM, &test_with(&[call]))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`x * 2`") && line.contains("`x * 3`")),
            "{label}: {:?}",
            finding.missing
        );
    }
    // A non-ASCII iterable name must read the same, not panic the
    // header slice.
    let unicode = SUM.replace("xs", "ñs");
    let finding = finding_at(
        "loop-scale-unicode",
        &unicode,
        &test_with(&["expect(sum([0])).toBe(0);"]),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "loop-scale-unicode"
    );
    Ok(())
}

#[test]
fn a_discriminating_loop_input_keeps_exposed() -> Result<(), String> {
    for (label, calls) in [
        ("loop-scale-nonzero", vec!["expect(sum([2])).toBe(6);"]),
        (
            "loop-scale-mixed",
            vec!["expect(sum([0])).toBe(0);", "expect(sum([3])).toBe(9);"],
        ),
    ] {
        let finding = finding_at(label, SUM, &test_with(&calls))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn loop_inputs_the_header_rule_leaves_are_read_by_running_the_loop() -> Result<(), String> {
    for (label, call, expected) in [
        (
            "loop-scale-variable",
            "expect(sum(xs)).toBe(0);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "loop-scale-nonnumeric",
            "expect(sum([\"0\"] as any)).toBe(0);",
            ExposureClass::Exposed,
        ),
    ] {
        let test = if label == "loop-scale-variable" {
            format!(
                "import {{ it, expect }} from \"vitest\";\nimport {{ sum }} from \"../src/m\";\n\nit(\"t\", () => {{\n  const xs = [0];\n  {call}\n}});\n"
            )
        } else {
            test_with(&[call])
        };
        // The zero-only rule cannot read either input. Running the loop on
        // `[0]` gives 0 for both factors; a coerced text ends that reading.
        let finding = finding_at(label, SUM, &test)?;
        assert_eq!(finding.class, expected, "{label}");
    }
    Ok(())
}
