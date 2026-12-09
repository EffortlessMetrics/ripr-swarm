//! #18082: a component a `.tsx` test renders as JSX (`<Btn loading />`) and
//! imports through a barrel relates like a call through the same barrel.
//! The controls pin barrels that do not hand the test this component: a
//! renamed re-export, a same-named component of the barrel itself, a mocked
//! barrel and a shadowing local.

use super::*;
use crate::domain::RelationReason;

const CHANGED: &str = "  <button>{loading ? 'wait' : 'go'}</button>";
const OWNER: &str = "export const Btn = ({ loading }: { loading?: boolean }) => (\n  <button>{loading ? 'wait' : 'go'}</button>\n);\n";
const RENDER: &str = "expect(render(<Btn loading />).container.textContent).toBe('wait');";

fn test_file(import_from: &str, setup: &str, body: &str) -> String {
    format!(
        "import {{ render }} from '@testing-library/react';\nimport {{ expect, test, vi }} from 'vitest';\nimport {{ Btn }} from '{import_from}';\n{setup}\ntest('renders the loading label', () => {{\n  {body}\n}});\n"
    )
}

/// Removes the scratch project when dropped, so a failed setup step leaves
/// no directory behind.
struct ScratchRoot(std::path::PathBuf);

impl Drop for ScratchRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The finding for the changed `Btn` line, with the test at `test_path`.
fn finding(label: &str, barrel: &str, test_path: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let _cleanup = ScratchRoot(root.clone());
    ts_write_file(&root.join("src/ui/btn.tsx"), OWNER)?;
    ts_write_file(&root.join("src/ui/index.ts"), barrel)?;
    ts_write_file(&root.join(test_path), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/ui/btn.tsx", &[(2, CHANGED)])],
    );
    result?
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding for `Btn`"))
}

#[test]
fn a_jsx_render_through_a_barrel_relates_the_component() -> Result<(), String> {
    for (label, barrel) in [
        ("jsx-barrel-star", "export * from './btn';\n"),
        ("jsx-barrel-named", "export { Btn } from './btn';\n"),
    ] {
        let finding = finding(
            label,
            barrel,
            "src/via_barrel.test.tsx",
            &test_file("./ui", "", RENDER),
        )?;
        assert_eq!(
            finding
                .related_tests
                .iter()
                .map(|related| related.relation_reason)
                .collect::<Vec<_>>(),
            vec![Some(RelationReason::ReExportChainFollowed)],
            "{label}: the render reaches the component through the barrel"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_barrel_that_does_not_hand_the_test_this_component_stays_unrelated() -> Result<(), String> {
    for (label, barrel, test_path, test) in [
        (
            "jsx-barrel-renamed",
            "export { Btn as Other } from './btn';\n",
            "src/via_barrel.test.tsx",
            test_file("./ui", "", RENDER),
        ),
        (
            "jsx-barrel-own-btn",
            "export const Btn = () => null;\n",
            "src/via_barrel.test.tsx",
            test_file("./ui", "", RENDER),
        ),
        (
            "jsx-barrel-mocked",
            "export * from './btn';\n",
            "src/via_barrel.test.tsx",
            test_file("./ui", "vi.mock('./ui');", RENDER),
        ),
        (
            "jsx-barrel-shadowed",
            "export * from './btn';\n",
            "src/via_barrel.test.tsx",
            test_file(
                "./ui",
                "",
                "const Btn = () => null;\n  expect(render(<Btn />).container.textContent).toBe('');",
            ),
        ),
    ] {
        let finding = finding(label, barrel, test_path, &test)?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: expected no related test, got {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}
