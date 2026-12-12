//! #18263: a changed arm of a JSX ternary over a destructured prop keeps
//! `exposed` only when some related render can select it; when every render's
//! literal props leave it untaken it reads `reachable_unrevealed` with
//! infection `no`, the JSX counterpart of the #8569 `if`-arm rule.

use super::*;

const BTN: &str = "export const Btn = ({ loading }: { loading?: boolean }) => (\n  <button>{loading ? 'busy' : 'go'}</button>\n);\n";
const HEADER: &str = "import { render } from '@testing-library/react';\nimport { expect, test } from 'vitest';\nimport { Btn } from './ui/btn';\n";

fn finding(label: &str, owner: &str, body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/ui/btn.tsx"), owner)?;
    ts_write_file(
        &root.join("src/btn.test.tsx"),
        &format!("{HEADER}\ntest('t', () => {{\n{body}\n}});\n"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/ui/btn.tsx"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: "  <button>{loading ? 'busy' : 'go'}</button>".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: "  <button>{loading ? 'wait' : 'go'}</button>".to_string(),
            new_side_line: 2,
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
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn a_render_that_never_selects_the_changed_arm_withdraws_exposed() -> Result<(), String> {
    for (label, body) in [
        (
            "jsx-arm-absent",
            "  expect(render(<Btn />).container.textContent).toBe('go');",
        ),
        (
            "jsx-arm-false",
            "  expect(render(<Btn loading={false} />).container.textContent).toBe('go');",
        ),
    ] {
        let finding = finding(label, BTN, body)?;
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed, "{label}");
    }
    Ok(())
}

#[test]
fn a_render_that_may_select_the_changed_arm_keeps_exposed() -> Result<(), String> {
    let defaulted = BTN.replace("({ loading }", "({ loading = true }");
    for (label, owner, body) in [
        (
            "jsx-arm-selected",
            BTN,
            "  expect(render(<Btn loading />).container.textContent).toBe('wait');",
        ),
        (
            "jsx-arm-spread",
            BTN,
            "  const props = { loading: true };\n  expect(render(<Btn {...props} />).container.textContent).toBe('go');",
        ),
        (
            "jsx-arm-non-literal",
            BTN,
            "  const on = true;\n  expect(render(<Btn loading={on} />).container.textContent).toBe('go');",
        ),
        (
            "jsx-arm-defaulted",
            defaulted.as_str(),
            "  expect(render(<Btn />).container.textContent).toBe('go');",
        ),
    ] {
        let finding = finding(label, owner, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
