//! RIPR-SPEC-0243 / #20984: a component that tests reach only through another
//! component relates to them, like a function called across modules. Every row is
//! driven through the built binary.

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
/// `src/Svg.tsx`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-rendered-component-{}-{}",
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
        "src/Svg.tsx",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/Svg.tsx b/src/Svg.tsx\n--- a/src/Svg.tsx\n+++ b/src/Svg.tsx\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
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

const SVG: &str = "const Svg = (props: { title?: string }) => (
  <svg role=\"img\">
    <title>{props.title ?? 'Loading...'}</title>
  </svg>
)
export default Svg
";

const FACEBOOK: &str = "import Svg from './Svg'

const Facebook = (props: { title?: string }) => <Svg {...props} />
export default Facebook
";

const TEST: &str = "import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import Facebook from '../src/Facebook'

it('names the image', () => {
  const { container } = render(<Facebook />)
  expect(container.textContent).toBe('Loading...')
})
";

fn edited(facebook: &str, test: &str) -> Result<Value, String> {
    report(
        &[("src/Facebook.tsx", facebook), ("test/a.test.tsx", test)],
        SVG,
        "Loading...",
        "Loading",
    )
}

/// The rendering test is listed, and the reach is never more than unknown.
fn assert_unknown_through_the_parent(report: &Value, case: &str) {
    let finding = &report["findings"][0];
    assert_eq!(
        finding["classification"], "static_unknown",
        "{case}: {finding}"
    );
    assert_eq!(
        finding["related_tests"][0]["name"], "names the image",
        "{case}: {finding}"
    );
}

#[test]
fn a_component_rendered_by_the_tested_component_relates() -> Result<(), String> {
    let nested = FACEBOOK.replace("<Svg {...props} />", "<div><Svg {...props} /></div>");
    let memo = "import { memo } from 'react'
import Svg from './Svg'

const Facebook = memo((props: { title?: string }) => <Svg {...props} />)
export default Facebook
";
    let member_memo = memo
        .replace("import { memo }", "import React")
        .replace("= memo(", "= React.memo(");
    let forward_ref = "import * as React from 'react'
import Svg from './Svg'

export default React.forwardRef((props: { title?: string }, ref) => <Svg {...props} />)
";
    for (case, facebook) in [
        ("direct", FACEBOOK),
        ("nested element", nested.as_str()),
        ("inside memo", memo),
        ("inside React.memo", member_memo.as_str()),
        ("inside a default-exported React.forwardRef", forward_ref),
    ] {
        assert_unknown_through_the_parent(&edited(facebook, TEST)?, case);
    }
    Ok(())
}

const CLASS_PARENT: &str = "import React from 'react'
import Svg from './Svg'

export default class Facebook extends React.Component<{ title?: string }> {
  render() {
    return <Svg {...this.props} />
  }
}
";

#[test]
fn a_component_rendered_by_a_class_component_relates() -> Result<(), String> {
    let helper = CLASS_PARENT.replace("  render() {", "  image() {").replace(
        "  }\n}\n",
        "  }\n\n  render() {\n    return <div>{this.image()}</div>\n  }\n}\n",
    );
    for (case, facebook) in [
        ("in render", CLASS_PARENT),
        ("in a method render calls", helper.as_str()),
    ] {
        assert_unknown_through_the_parent(&edited(facebook, TEST)?, case);
    }
    Ok(())
}

/// The class renders a component of its own module, and that one renders `Svg`.
/// The rendering test is named, and nothing is claimed about what it notices.
#[test]
fn a_class_component_leads_to_what_its_own_children_render() -> Result<(), String> {
    let nested = CLASS_PARENT
        .replace(
            "export default class",
            "const Inner = () => <Svg />\n\nexport default class",
        )
        .replace("<Svg {...this.props} />", "<Inner />");
    let report = edited(&nested, TEST)?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    let missing = finding["missing"].to_string();
    assert!(missing.contains("whose code leads to it"), "{missing}");
    // Not when `render` leaves the child out.
    let unused = nested.replace(
        "  render() {",
        "  render() {\n    return <p />\n  }\n\n  image() {",
    );
    let report = edited(&unused, TEST)?;
    assert_eq!(
        report["findings"][0]["classification"], "no_static_path",
        "{report}"
    );
    Ok(())
}

#[test]
fn a_component_that_is_not_rendered_there_keeps_no_static_path() -> Result<(), String> {
    let other = FACEBOOK.replace("'./Svg'", "'./Other'");
    let shadowed = FACEBOOK.replace(
        "(props: { title?: string }) =>",
        "({ Svg, ...props }: { Svg: () => null; title?: string }) =>",
    );
    let intrinsic = FACEBOOK.replace("<Svg {...props} />", "<svg />");
    let mocked = TEST.replace("it('names", "vi.mock('../src/Svg')\n\nit('names");
    let not_react = CLASS_PARENT.replace("from 'react'", "from './base'");
    let unused_method = CLASS_PARENT.replace(
        "  render() {",
        "  render() {\n    return <p />\n  }\n\n  image() {",
    );
    for (case, facebook, test) in [
        ("another module's Svg", other.as_str(), TEST),
        ("a parameter named Svg", shadowed.as_str(), TEST),
        ("an intrinsic element", intrinsic.as_str(), TEST),
        ("the child is mocked", FACEBOOK, mocked.as_str()),
        (
            "a class whose base is not React's",
            not_react.as_str(),
            TEST,
        ),
        ("a method render does not use", unused_method.as_str(), TEST),
    ] {
        let report = edited(facebook, test)?;
        assert_eq!(
            report["findings"][0]["classification"], "no_static_path",
            "{case}: {report}"
        );
    }
    Ok(())
}
