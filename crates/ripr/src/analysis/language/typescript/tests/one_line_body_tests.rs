//! #22980: the braces of a one-line function body hold statements. Its
//! `sum = sum + x` is no default of a destructured field.

use super::*;

fn finding(label: &str, body: &str, (old, new): (&str, &str)) -> Result<Finding, String> {
    let before = format!(
        "export function total(xs: number[], opts: {{ by?: number }} = {{}}) {{\n  let sum = 0;\n{body}  return sum;\n}}\n"
    );
    let line = before
        .lines()
        .position(|text| text.contains(old))
        .ok_or_else(|| format!("{label}: no line to change"))?;
    let text = before.lines().nth(line).unwrap_or_default().to_string();
    let after = text.replace(old, new);
    let test = "import { it, expect } from 'vitest';\nimport { total } from '../src/m';\n\nit('sums', () => {\n  expect(total([1, 2], { by: 0 })).toBe(3);\n});\n";
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), &before.replace(&text, &after))?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
    let changed = |text: String| crate::analysis::diff::ChangedLine {
        line: line + 1,
        text,
        new_side_line: line + 1,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/m.ts"),
            added_lines: vec![changed(after)],
            removed_lines: vec![changed(text)],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?.findings.into_iter().next();
    finding.ok_or_else(|| format!("{label}: expected a finding"))
}

fn asks_to_omit_a_field(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|missing| missing.contains("destructured field"))
}

#[test]
fn an_assignment_in_a_one_line_body_is_no_destructured_default() -> Result<(), String> {
    for (label, body) in [
        (
            "arrow",
            "  const add = (x: number) => { sum = sum + x; };\n  xs.forEach((x) => add(x));\n",
        ),
        (
            "function-expression",
            "  const add = function (x: number) { sum = sum + x; };\n  xs.forEach((x) => add(x));\n",
        ),
        (
            "callback",
            "  const seen = xs.map((x) => { sum = sum + x; return x; });\n  if (seen.length > 9) return 0;\n",
        ),
    ] {
        let finding = finding(label, body, ("sum + x", "sum - x"))?;
        assert!(!asks_to_omit_a_field(&finding), "{label}: {finding:?}");
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_changed_default_of_a_pattern_keeps_its_sentence() -> Result<(), String> {
    let body = "  const { by = 0 } = opts;\n  for (const x of xs) sum += x;\n  sum += by;\n";
    let finding = finding("pattern", body, ("by = 0", "by = 1"))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(asks_to_omit_a_field(&finding), "{finding:?}");
    Ok(())
}
