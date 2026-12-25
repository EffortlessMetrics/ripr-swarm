//! RIPR-SPEC-0243 / #21317: a hook or composable that only a component of the
//! test file runs relates to the tests that name the component. Every row is
//! driven through the built binary. #21359: the same holds for a component that
//! uses the changed code's component by name in another file.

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
/// `src/use.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-test-file-component-{}-{}",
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
        r#"{"type":"module","devDependencies":{"vitest":"*","react":"*","vue":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(root, "src/use.ts", &source.replacen(old_line, &new_line, 1))?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/use.ts b/src/use.ts\n--- a/src/use.ts\n+++ b/src/use.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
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

const HOOK: &str = "function suffix(name: string) {
  return name + '!'
}

export function useLabel(name: string) {
  return { text: suffix(name) }
}
";

const PROBE: &str = "function Probe() { const { text } = useLabel('a'); return <p>{text}</p> }";

const RENDER: &str = "  const { container } = render(<Probe />)
  expect(container.textContent).toBe('a!')
";

fn react_test(declarations: &str, body: &str) -> String {
    format!(
        "import {{ render }} from '@testing-library/react'\nimport {{ expect, it, vi }} from 'vitest'\nimport {{ useLabel }} from '../src/use'\n\n{declarations}\n\nit('shows the label', () => {{\n{body}}})\n"
    )
}

fn edited(files: &[(&str, &str)]) -> Result<Value, String> {
    report(files, HOOK, "'!'", "'?'")
}

#[test]
fn a_component_of_the_test_file_relates_its_tests_to_the_hook() -> Result<(), String> {
    let nested = format!("{PROBE}\nconst App = () => <main><Probe /></main>");
    let vue = "import { mount } from '@vue/test-utils'
import { defineComponent, h } from 'vue'
import { expect, it } from 'vitest'
import { useLabel } from '../src/use'

const control = defineComponent({
  setup() {
    const { text } = useLabel('a')
    return () => h('p', text)
  },
})

it('shows the label', () => {
  const wrapper = mount(control)
  expect(wrapper.text()).toBe('a!')
})
";
    let through_a_module = "import { useLabel } from './use'
export const useTitle = () => useLabel('a').text
";
    let through_test = react_test("const Probe = () => <p>{useTitle()}</p>", RENDER).replace(
        "{ useLabel } from '../src/use'",
        "{ useTitle } from '../src/title'",
    );
    for (case, component, path, test) in [
        (
            "a function component",
            "Probe",
            "test/a.test.tsx",
            react_test(PROBE, RENDER),
        ),
        (
            "a component that renders it",
            "App",
            "test/a.test.tsx",
            react_test(&nested, &RENDER.replace("<Probe />", "<App />")),
        ),
        (
            "a Vue component",
            "control",
            "test/a.test.ts",
            vue.to_string(),
        ),
        (
            "through another module",
            "Probe",
            "test/a.test.tsx",
            through_test,
        ),
    ] {
        let report = edited(&[("src/title.ts", through_a_module), (path, &test)])?;
        let finding = &report["findings"][0];
        assert_eq!(
            finding["classification"], "static_unknown",
            "{case}: {finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["name"], "shows the label",
            "{case}: {finding}"
        );
        let missing = finding["missing"].to_string();
        assert!(
            missing.contains(&format!("a test-file component (`{component}`)")),
            "{case}: {missing}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_does_not_run_the_hook_stays_unlinked() -> Result<(), String> {
    let mocked = format!("vi.mock('../src/use')\n{PROBE}");
    for (case, test) in [
        (
            "the component is never named",
            react_test(PROBE, &RENDER.replace("<Probe />", "<p>a!</p>")),
        ),
        (
            "the test declares its own",
            react_test(PROBE, &format!("  const Probe = () => <p>a!</p>\n{RENDER}")),
        ),
        ("the hook is mocked", react_test(&mocked, RENDER)),
        (
            "the component binds the name itself",
            react_test(
                "function Probe({ useLabel }: any) { const { text } = useLabel('a'); return <p>{text}</p> }",
                RENDER,
            ),
        ),
        (
            "another module's hook",
            react_test(PROBE, RENDER).replace("'../src/use'", "'../src/other'"),
        ),
    ] {
        let report = edited(&[("test/a.test.tsx", &test)])?;
        let finding = &report["findings"][0];
        assert_eq!(
            finding["classification"], "no_static_path",
            "{case}: {finding}"
        );
    }
    Ok(())
}

/// A test that calls the hook itself is nearer evidence, so the component
/// neither lowers its credit nor joins the related tests.
#[test]
fn a_direct_call_decides_alone() -> Result<(), String> {
    let direct = "import { expect, it } from 'vitest'
import { useLabel } from '../src/use'

it('returns the label', () => {
  expect(useLabel('a').text).toBe('a!')
})
";
    let probe = react_test(PROBE, RENDER);
    let alone = edited(&[("test/b.test.ts", direct)])?;
    let both = edited(&[("test/a.test.tsx", &probe), ("test/b.test.ts", direct)])?;
    let summary = |report: &Value| {
        let finding = &report["findings"][0];
        (
            finding["classification"].clone(),
            finding["related_tests"].clone(),
        )
    };
    assert_ne!(
        alone["findings"][0]["classification"], "no_static_path",
        "{alone}"
    );
    assert_eq!(summary(&alone), summary(&both));
    Ok(())
}

const LEAF: &str = "import { useLabel } from './use'
const Leaf = () => <p>{useLabel('a').text}</p>
export default Leaf
";

const WHOLE: &str = "import React from 'react'
import Parent from './Parent'
const Base = () => <main><Parent /></main>
export const Whole = React.memo(Base)
";

const CLASS_PARENT: &str = "import React from 'react'
import Leaf from './Leaf'
class Parent extends React.Component { render() { return <Leaf /> } }
export default Parent
";

/// The finding when a test renders `rendered` from `module`, with `parent` as
/// the component between `Leaf` and `Whole`.
fn rendered(parent: &str, module: &str, import: &str, rendered: &str) -> Result<Value, String> {
    let test = format!(
        "import {{ render }} from '@testing-library/react'\nimport {{ expect, it }} from 'vitest'\nimport {import} from '../src/{module}'\n\nit('shows the label', () => {{\n  const {{ container }} = render(<{rendered} />)\n  expect(container.textContent).toBe('a!')\n}})\n"
    );
    let report = edited(&[
        ("src/Leaf.tsx", LEAF),
        ("src/Parent.tsx", parent),
        ("src/Whole.tsx", WHOLE),
        ("test/a.test.tsx", &test),
    ])?;
    Ok(report["findings"][0].clone())
}

#[test]
fn a_component_built_from_the_parent_relates() -> Result<(), String> {
    let function_parent =
        "import Leaf from './Leaf'\nconst Parent = () => <Leaf />\nexport default Parent\n";
    for (case, parent, module, import, name) in [
        (
            "a class component",
            CLASS_PARENT,
            "Parent",
            "Parent",
            "Parent",
        ),
        (
            "memo above a class",
            CLASS_PARENT,
            "Whole",
            "{ Whole }",
            "Whole",
        ),
        (
            "memo above a function",
            function_parent,
            "Whole",
            "{ Whole }",
            "Whole",
        ),
    ] {
        let finding = rendered(parent, module, import, name)?;
        assert_eq!(
            finding["classification"], "static_unknown",
            "{case}: {finding}"
        );
        let missing = finding["missing"].to_string();
        assert!(
            missing.contains(&format!("a rendered component (`{name}`)")),
            "{case}: {missing}"
        );
    }
    Ok(())
}

#[test]
fn a_component_that_does_not_use_the_parent_stays_unlinked() -> Result<(), String> {
    let unrelated = "import React from 'react'
import Leaf from './Leaf'
export const Other = () => <Leaf />
class Parent extends React.Component { render() { return <p>a!</p> } }
export default Parent
";
    let shadowed = "import React from 'react'
import Leaf from './Leaf'
class Parent extends React.Component { render() { const Leaf = () => <p>a!</p>; return <Leaf /> } }
export default Parent
";
    for (case, parent) in [
        ("another export uses it", unrelated),
        ("a local of the name", shadowed),
    ] {
        let finding = rendered(parent, "Whole", "{ Whole }", "Whole")?;
        assert_eq!(
            finding["classification"], "no_static_path",
            "{case}: {finding}"
        );
    }
    Ok(())
}
