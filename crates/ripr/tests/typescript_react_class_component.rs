//! RIPR-SPEC-0243 / #20703: a test that renders a React class component relates
//! to the class's methods, and a `render` imported from a testing library is not
//! the class's own `render`. Every row is driven through the built binary.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The JSON report for a one-line edit (`from` to `to`) of the owner file
/// `src/Greeting.tsx`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-class-component-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*","react":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "src/Greeting.tsx",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/Greeting.tsx b/src/Greeting.tsx\n--- a/src/Greeting.tsx\n+++ b/src/Greeting.tsx\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
            line = at + 1
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([_]) => Ok(report),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const GREETING: &str = "import { Component } from 'react'

export class Greeting extends Component<{ name?: string }> {
  state = { failed: false }

  componentDidCatch() {
    this.setState({ failed: true })
  }

  label() {
    return 'Hello'
  }

  render() {
    return <span title=\"greeting\">{this.label()} stranger</span>
  }
}
";

const TEST: &str = "import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import { Greeting } from '../src/Greeting'

it('greets a stranger', () => {
  const { container } = render(<Greeting />)
  expect(container.textContent).toBe('Hello stranger')
})
";

fn edited(source: &str, test: &str, from: &str, to: &str) -> Result<Value, String> {
    report(&[("test/Greeting.test.tsx", test)], source, from, to)
}

/// The finding relates the rendering test, reads unknown and says why.
fn assert_unknown_through_the_render(report: &Value, method: &str) {
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(
        finding["related_tests"][0]["name"], "greets a stranger",
        "{finding}"
    );
    assert!(
        finding["missing"].to_string().contains(&format!(
            "reach `{method}` only through a rendered component (`Greeting`)"
        )),
        "{finding}"
    );
    let next_step = finding["recommended_next_step"].to_string();
    assert!(
        next_step.contains("the related test renders the component"),
        "{next_step}"
    );
}

fn assert_no_path_and_no_alias_advice(report: &Value, case: &str) {
    let finding = &report["findings"][0];
    assert_eq!(
        finding["classification"], "no_static_path",
        "{case}: {finding}"
    );
    assert!(
        !finding.to_string().contains("tsconfig"),
        "{case}: {finding}"
    );
}

#[test]
fn a_rendered_class_component_relates_its_methods() -> Result<(), String> {
    for (method, from, to) in [
        ("render", "title=\"greeting\"", "title=\"hello\""),
        ("label", "'Hello'", "'Hi'"),
        ("componentDidCatch", "failed: true", "failed: false"),
    ] {
        assert_unknown_through_the_render(&edited(GREETING, TEST, from, to)?, method);
    }
    Ok(())
}

#[test]
fn a_default_export_and_a_react_member_base_are_components() -> Result<(), String> {
    let source = GREETING
        .replace("import { Component }", "import * as React")
        .replace(
            "export class Greeting extends Component",
            "export default class Greeting extends React.PureComponent",
        );
    let test = TEST.replace("import { Greeting }", "import Greeting");
    let report = edited(&source, &test, "title=\"greeting\"", "title=\"hello\"")?;
    assert_unknown_through_the_render(&report, "render");
    Ok(())
}

#[test]
fn a_snapshot_of_the_rendered_class_is_not_credited() -> Result<(), String> {
    let test = TEST.replace(
        "expect(container.textContent).toBe('Hello stranger')",
        "expect(container).toMatchInlineSnapshot(`<div />`)",
    );
    let report = edited(GREETING, &test, "failed: true", "failed: false")?;
    assert_unknown_through_the_render(&report, "componentDidCatch");
    Ok(())
}

#[test]
fn a_free_render_call_is_not_the_class_method() -> Result<(), String> {
    let elsewhere = TEST
        .replace("import { Greeting } from '../src/Greeting'\n", "")
        .replace("<Greeting />", "<p>Hello stranger</p>");
    let mocked = TEST.replace("it('greets", "vi.mock('../src/Greeting')\n\nit('greets");
    let local_base = GREETING.replace("from 'react'", "from './base'");
    for (case, source, test) in [
        (
            "the test renders something else",
            GREETING,
            elsewhere.as_str(),
        ),
        ("the module is mocked", GREETING, mocked.as_str()),
        ("the base is not React's", local_base.as_str(), TEST),
    ] {
        let report = edited(source, test, "title=\"greeting\"", "title=\"hello\"")?;
        assert_no_path_and_no_alias_advice(&report, case);
    }
    Ok(())
}

/// #20703: a class component is often exported only through a wrapper. A test
/// that renders the wrapper may run the changed method.
#[test]
fn a_test_that_renders_a_wrapper_of_the_class_is_not_without_a_path() -> Result<(), String> {
    let private = GREETING.replace("export class", "class");
    let named = TEST
        .replace("{ Greeting }", "{ Loud }")
        .replace("<Greeting />", "<Loud />");
    let default = TEST.replace("import { Greeting }", "import Greeting");
    for (case, source, tail, test) in [
        (
            "a default export of a call",
            &private,
            "export default connect(mapState)(Greeting)\n",
            &default,
        ),
        (
            "a default export of a wrapped local",
            &private,
            "const Wrapped = memo(Greeting)\nexport default Wrapped\n",
            &default,
        ),
        (
            "a named wrapper",
            &private,
            "export const Loud = withTheme(Greeting)\n",
            &named,
        ),
        (
            "a function component that renders it",
            &private,
            "export const Loud = (props) => <Greeting {...props} />\n",
            &named,
        ),
        (
            "a subclass",
            &private,
            "export class Loud extends Greeting {}\n",
            &named,
        ),
    ] {
        let source = format!("{source}\n{tail}");
        let report = edited(&source, test, "title=\"greeting\"", "title=\"hello\"")
            .map_err(|error| format!("{case}: {error}"))?;
        let finding = &report["findings"][0];
        assert_eq!(
            finding["classification"], "static_unknown",
            "{case}: {finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["name"], "greets a stranger",
            "{case}: {finding}"
        );
    }
    // An export that does not use the class leads nowhere.
    let other = format!("{private}\nexport const Loud = () => <p>Greeting</p>\n");
    let report = edited(&other, &named, "title=\"greeting\"", "title=\"hello\"")?;
    assert_no_path_and_no_alias_advice(&report, "an unrelated export");
    Ok(())
}
