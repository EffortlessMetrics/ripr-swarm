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

/// The finding relates the rendering test through the export it renders.
fn assert_unknown_through(report: &Value, export: &str, case: &str) {
    let finding = &report["findings"][0];
    assert_eq!(
        finding["classification"], "static_unknown",
        "{case}: {finding}"
    );
    assert_eq!(
        finding["related_tests"][0]["name"], "greets a stranger",
        "{case}: {finding}"
    );
    assert!(
        finding["missing"].to_string().contains(&format!(
            "reach `render` only through a rendered component ({export})"
        )),
        "{case}: {finding}"
    );
}

/// The edit of `render` when the test imports with `import` and renders
/// `element`, with `added` at the end of the component's module and `files`
/// beside it.
fn rendered(
    source: &str,
    added: &str,
    files: &[(&str, &str)],
    import: &str,
    element: &str,
) -> Result<Value, String> {
    let test = TEST
        .replace("import { Greeting } from '../src/Greeting'", import)
        .replace("<Greeting />", element);
    let mut all = vec![("test/Greeting.test.tsx", test.as_str())];
    all.extend(files);
    report(
        &all,
        &format!("{source}{added}"),
        "title=\"greeting\"",
        "title=\"hello\"",
    )
}

/// A test rarely renders the bare class: it renders what the module exports.
#[test]
fn a_component_built_from_the_class_relates_its_methods() -> Result<(), String> {
    let private = GREETING.replace("export class", "class");
    for (case, source, added, import, element, export) in [
        (
            "connected default export",
            GREETING,
            "export default connect((s) => s)(Greeting)\n",
            "import Connected from '../src/Greeting'",
            "<Connected />",
            "the module's default export",
        ),
        (
            "connected private class",
            private.as_str(),
            "export default connect((s) => s)(Greeting)\n",
            "import Connected from '../src/Greeting'",
            "<Connected />",
            "the module's default export",
        ),
        (
            "memo in an export list",
            GREETING,
            "const Memo = memo(Greeting)\nexport { Memo as Fast }\n",
            "import { Fast } from '../src/Greeting'",
            "<Fast />",
            "`Fast`",
        ),
        (
            "subclass",
            GREETING,
            "export class Fancy extends Greeting {}\n",
            "import { Fancy } from '../src/Greeting'",
            "<Fancy />",
            "`Fancy`",
        ),
        (
            "function component",
            GREETING,
            "const Inner = () => <Greeting />\nexport function Page() { return <Inner /> }\n",
            "import { Page } from '../src/Greeting'",
            "<Page />",
            "`Page`",
        ),
        (
            "createElement",
            GREETING,
            "",
            "import { Greeting } from '../src/Greeting'",
            "createElement(Greeting)",
            "`Greeting`",
        ),
        (
            "createElement of a wrapper",
            GREETING,
            "export const Themed = withTheme(Greeting)\n",
            "import { Themed } from '../src/Greeting'",
            "createElement(Themed)",
            "`Themed`",
        ),
    ] {
        let report = rendered(source, added, &[], import, element)?;
        assert_unknown_through(&report, export, case);
    }
    Ok(())
}

#[test]
fn a_component_another_module_builds_from_the_class_relates_its_methods() -> Result<(), String> {
    for (case, module) in [
        ("memo", "export const Page = memo(Greeting)\n"),
        ("render", "export function Page() { return <Greeting /> }\n"),
        ("subclass", "export class Page extends Greeting {}\n"),
    ] {
        let page = format!("import {{ Greeting }} from './Greeting'\n{module}");
        let report = rendered(
            GREETING,
            "",
            &[("src/Page.tsx", &page)],
            "import { Page } from '../src/Page'",
            "<Page />",
        )?;
        assert_unknown_through(&report, "`Page`", case);
    }
    Ok(())
}

#[test]
fn an_export_that_does_not_use_the_class_is_not_the_component() -> Result<(), String> {
    for (case, added) in [
        (
            "another component",
            "export const Page = memo(() => null)\n",
        ),
        (
            "the name is shadowed",
            "export const Page = ({ Greeting }) => <Greeting />\n",
        ),
        (
            "the class is only a type",
            "export const Page = (props: { of?: Greeting }) => null\n",
        ),
    ] {
        let report = rendered(
            GREETING,
            added,
            &[],
            "import { Page } from '../src/Greeting'",
            "<Page />",
        )?;
        assert_no_path_and_no_alias_advice(&report, case);
    }
    // The other module is mocked, so its wrapper never renders the class.
    let mocked = "import { Page } from '../src/Page'\nvi.mock('../src/Page')";
    let page = "import { Greeting } from './Greeting'\nexport const Page = memo(Greeting)\n";
    let report = rendered(GREETING, "", &[("src/Page.tsx", page)], mocked, "<Page />")?;
    assert_no_path_and_no_alias_advice(&report, "mocked wrapper module");
    Ok(())
}

/// The other module imports the class, or what is built from it, by a public
/// name that is not the declared one.
#[test]
fn a_component_exported_under_another_name_relates_through_another_module() -> Result<(), String> {
    let private = GREETING.replace("export class", "class");
    for (case, added) in [
        ("the class", "export { Greeting as Hello }\n"),
        (
            "a wrapper",
            "const Fast = memo(Greeting)\nexport { Fast as Hello }\n",
        ),
    ] {
        let report = rendered(
            &private,
            added,
            &[(
                "src/Page.tsx",
                "import { Hello } from './Greeting'\nexport function Page() { return <Hello /> }\n",
            )],
            "import { Page } from '../src/Page'",
            "<Page />",
        )?;
        assert_unknown_through(&report, "`Page`", case);
    }
    // `Hello` is another component of the same module.
    let report = rendered(
        GREETING,
        "const Other = () => null\nexport { Other as Hello }\n",
        &[(
            "src/Page.tsx",
            "import { Hello } from './Greeting'\nexport function Page() { return <Hello /> }\n",
        )],
        "import { Page } from '../src/Page'",
        "<Page />",
    )?;
    assert_no_path_and_no_alias_advice(&report, "another component under the name");
    Ok(())
}

#[test]
fn a_test_that_replaces_the_changed_method_does_not_reach_it() -> Result<(), String> {
    for (case, line) in [
        (
            "spy",
            "vi.spyOn(Greeting.prototype, 'render').mockImplementation(() => null)",
        ),
        ("assignment", "Greeting.prototype.render = () => null"),
    ] {
        let test = TEST.replace(
            "  const { container }",
            &format!("  {line}\n  const {{ container }}"),
        );
        let report = edited(GREETING, &test, "title=\"greeting\"", "title=\"hello\"")?;
        assert_no_path_and_no_alias_advice(&report, case);
    }
    // A spy that only listens leaves the real method running.
    let test = TEST.replace(
        "  const { container }",
        "  vi.spyOn(Greeting.prototype, 'render')\n  const { container }",
    );
    let report = edited(GREETING, &test, "title=\"greeting\"", "title=\"hello\"")?;
    assert_unknown_through_the_render(&report, "render");
    Ok(())
}
