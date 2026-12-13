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
        // The line runs (its condition and the other arm do); the changed
        // arm does not (CodeRabbit on #18310).
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("The changed arm never renders under the tests")),
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            !finding
                .missing
                .iter()
                .any(|line| line.contains("changed line never runs")),
            "{label}"
        );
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
            "jsx-arm-local-render",
            BTN,
            "  const render = (el: any) => el.type({ loading: true });\n  expect(render(<Btn />).container.textContent).toBe('wait');",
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

/// `finding` with its own owner, import header and changed line 2.
fn finding_with(
    label: &str,
    owner: &str,
    header: &str,
    body: &str,
    (new, old): (&str, &str),
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/ui/btn.tsx"), owner)?;
    ts_write_file(
        &root.join("src/btn.test.tsx"),
        &format!("{header}\ntest('t', () => {{\n{body}\n}});\n"),
    )?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/ui/btn.tsx"),
        added_lines: vec![line(new)],
        removed_lines: vec![line(old)],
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
fn a_react_key_is_not_read_as_a_prop() -> Result<(), String> {
    // React keeps `key` off the props, so `<Btn key="item-1" />` renders the
    // alternate the attribute would seem to skip (Devin on #18310).
    let new = "  <button>{key ? 'named' : 'gone'}</button>";
    let old = "  <button>{key ? 'named' : 'go'}</button>";
    let owner = format!("export const Btn = ({{ key }}: {{ key?: string }}) => (\n{new}\n);\n");
    let finding = finding_with(
        "jsx-arm-key",
        &owner,
        HEADER,
        "  expect(render(<Btn key=\"item-1\" />).container.textContent).toBe('go');",
        (new, old),
    )?;
    assert_ne!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn a_jsx_text_space_edit_in_the_rendered_arm_is_a_change() -> Result<(), String> {
    // Both arms change; the rendered alternate only loses a JSX text space,
    // which the test sees (Devin on #18310).
    let new = "  <button>{loading ? 'busy' : <span>Gonow</span>}</button>";
    let old = "  <button>{loading ? 'wait' : <span>Go now</span>}</button>";
    let owner =
        format!("export const Btn = ({{ loading }}: {{ loading?: boolean }}) => (\n{new}\n);\n");
    let finding = finding_with(
        "jsx-arm-text-space",
        &owner,
        HEADER,
        "  expect(render(<Btn />).container.textContent).toBe('Go now');",
        (new, old),
    )?;
    assert_ne!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn a_second_import_binding_of_the_owner_is_read_too() -> Result<(), String> {
    // `<LoadingBtn loading />` selects the changed arm through an alias the
    // relation did not name (Devin on #18310).
    let header = HEADER.replace("import { Btn }", "import { Btn, Btn as LoadingBtn }");
    let finding = finding_with(
        "jsx-arm-two-bindings",
        BTN,
        &header,
        "  expect(render(<Btn />).container.textContent).toBe('go');\n  expect(render(<LoadingBtn loading />).container.textContent).toBe('wait');",
        (
            "  <button>{loading ? 'busy' : 'go'}</button>",
            "  <button>{loading ? 'wait' : 'go'}</button>",
        ),
    )?;
    assert_ne!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn an_imported_undefined_keeps_exposed() -> Result<(), String> {
    // `vitest` passes the import check, so the classifier reaches the
    // imported-`undefined` guard (CodeRabbit on #18310).
    let header = HEADER.replace(
        "import { expect, test } from 'vitest';",
        "import { expect, test, expect as undefined } from 'vitest';",
    );
    assert_ne!(header, HEADER);
    let finding = finding_with(
        "jsx-arm-imported-undefined",
        BTN,
        &header,
        "  expect(render(<Btn loading={undefined} />).container.textContent).toBe('go');",
        (
            "  <button>{loading ? 'busy' : 'go'}</button>",
            "  <button>{loading ? 'wait' : 'go'}</button>",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_element_read_for_its_type_by_a_computed_key_is_not_withdrawn() -> Result<(), String> {
    // `<C loading />` renders the owner under another tag; the guard must
    // not read `<Btn />` as the only render (CodeRabbit on #18310). The base
    // verdict stands (the oracle grip of `<C />` is the classifier's own).
    let finding = finding(
        "jsx-arm-computed-type",
        BTN,
        "  const C = (<Btn /> as any)['ty' + 'pe'];\n  expect(render(<C loading />).container.textContent).toBe('wait');",
    )?;
    assert_ne!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn an_escaped_identifier_in_the_test_body_keeps_exposed() -> Result<(), String> {
    let finding = finding(
        "jsx-arm-escaped-undefined",
        BTN,
        "  const undef\\u0069ned = true;\n  expect(render(<Btn loading={undefined} />).container.textContent).toBe('go');",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
