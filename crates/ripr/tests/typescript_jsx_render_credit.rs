//! #17571, RIPR-SPEC-0471 rule 2: a component test is credited when its
//! assertion holds on one version of the changed line only. The shapes that
//! must not be credited were collected by the reviews of #18729; Vitest passes
//! each of them on both versions, or RIPR cannot work them out. Every row is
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

/// The JSON report for `owner`, which reads `source` after `hunk`.
fn check(files: &[(&str, &str)], owner: &str, source: &str, hunk: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-render-credit-{}-{}",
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
    write_file(root, owner, source)?;
    write_file(
        root,
        "change.diff",
        &format!("diff --git a/{owner} b/{owner}\n--- a/{owner}\n+++ b/{owner}\n{hunk}"),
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
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

const OLD: &str = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";
const NEW: &str = "  return <span>{n > 9 ? \"10+\" : String(n)}</span>;";

/// The one finding for `old` becoming `new` in `Badge`.
fn finding_of(old: &str, new: &str, test: &str) -> Result<Value, String> {
    let report = check(
        &[("src/Badge.test.tsx", test)],
        "src/Badge.tsx",
        &format!("export function Badge({{ n }}: {{ n: number }}) {{\n{new}\n}}\n"),
        &format!("@@ -2 +2 @@\n-{old}\n+{new}\n"),
    )?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

fn class_of(old: &str, new: &str, test: &str) -> Result<String, String> {
    let finding = finding_of(old, new, test)?;
    Ok(finding["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn file(setup: &str, body: &str) -> String {
    format!(
        "import {{ render, screen }} from \"@testing-library/react\";\nimport {{ beforeEach, expect, test, vi }} from \"vitest\";\nimport {{ Badge }} from \"./Badge\";\n{setup}\ntest(\"badge\", () => {{\n{body}\n}});\n"
    )
}

#[test]
fn a_test_that_sees_the_change_is_credited() -> Result<(), String> {
    for body in [
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"10+\")).toBeInTheDocument();",
        // The test still expects the old text.
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={10} />);\n  expect(screen.queryByText(\"9+\")).not.toBeInTheDocument();",
        "  const { container } = render(<Badge n={10} />);\n  expect(container.querySelector(\"span\")).toHaveTextContent(\"10+\");",
        "  // render the badge, then read the screen\n  render(\n    <div>\n      <Badge n={10} />\n    </div>,\n  );\n  expect(screen.getByText(\"10+\").textContent).toBe(\"10+\");",
        "  const props = { n: 10 };\n  render(<Badge {...props} />);\n  expect(screen.getByText(\"10+\")).toBeTruthy();",
    ] {
        assert_eq!(class_of(OLD, NEW, &file("", body))?, "exposed", "{body}");
    }
    Ok(())
}

/// A stronger check beside it that says nothing about the change is not shown.
#[test]
fn the_check_that_notices_the_change_is_named() -> Result<(), String> {
    let body = "  render(<Badge n={10} />);\n  expect(1).toBe(1);\n  expect(screen.queryByText(\"9+\")).not.toBeInTheDocument();";
    let finding = finding_of(OLD, NEW, &file("", body))?;
    assert_eq!(finding["classification"], "exposed");
    let row = &finding["related_tests"][0];
    assert!(
        row["oracle"].to_string().contains("toBeInTheDocument"),
        "{finding}"
    );
    let evidence = finding["evidence"].to_string();
    assert!(
        evidence.contains("typescript_oracle_observed: screen.queryByText"),
        "{finding}"
    );
    // Two checks on one line are not told apart.
    let body = "  render(<Badge n={10} />);\n  expect(1).toBe(1); expect(screen.queryByText(\"9+\")).not.toBeInTheDocument();";
    let finding = finding_of(OLD, NEW, &file("", body))?;
    assert!(
        !finding["evidence"]
            .to_string()
            .contains("typescript_render_run"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_test_that_can_pass_without_the_change_is_not_credited() -> Result<(), String> {
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let shown = format!("  render(<Badge n={{10}} />);\n{query}");
    for body in [
        "  render(<Badge n={3} />);\n  expect(screen.getByText(\"3\")).toBeInTheDocument();",
        "  render(<Badge n={10} />);\n  expect(screen.getByText(/\\+/)).toBeInTheDocument();",
        "  render(<><Badge n={3} /><b>9+</b></>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={10} />);\n  expect(screen.getAllByRole(\"listitem\")).toHaveLength(1);",
        "  render(<Badge n={10} />);\n  expect(screen.findByText(\"9+\")).toBeTruthy();",
        "  render(<div><Badge n={3} /><Legend /></div>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={3} />, { wrapper: Legend });\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  renderWithLegend(<Badge n={3} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={3} label={PLUS} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    ] {
        assert_ne!(class_of(OLD, NEW, &file("", body))?, "exposed", "{body}");
    }
    for write in [
        "const screen = { getByText: (_t: string) => document.body };",
        "const render = renderWithTheme;",
        "document.querySelector('span')!.textContent = ['9', '+'].join('');",
        "screen.getByText(/1/).textContent = '9' + '+';",
        "patch();",
        "if (flag) { patch(); }",
        "expect(() => patch()).not.toThrow();",
    ] {
        let body = format!("  {write}\n{shown}");
        assert_ne!(class_of(OLD, NEW, &file("", &body))?, "exposed", "{write}");
    }
    for setup in [
        "beforeEach(() => { render(<Legend />); });",
        "patch();",
        "expect.extend({ toBeInTheDocument: patch });",
        "screen.getByText = () => document.body;",
        "test(\"earlier\", () => { document.body.append('9' + '+'); });",
        "vi.mock('react/jsx-dev-runtime', () => ({}));",
        "vi.mock(\"@testing-library/react\", () => ({ screen: {} }));",
    ] {
        assert_ne!(
            class_of(OLD, NEW, &file(setup, &shown))?,
            "exposed",
            "{setup}"
        );
    }
    for (old, new, body) in [
        // Another arm of the line renders the text for these props.
        (
            "  return <span>{n > 9 ? \"9+\" : n + \"+\"}</span>;",
            "  return <span>{n > 9 ? \"10+\" : n + \"+\"}</span>;",
            "  render(<Badge n={9} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
        (
            "  return <span>{n > 99 ? \"9+\" : n > 9 ? \"9+\" : String(n)}</span>;",
            "  return <span>{n > 99 ? \"9+\" : n > 9 ? \"10+\" : String(n)}</span>;",
            "  render(<Badge n={100} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
        // The text of one element, written in two pieces.
        (
            "  return <span data-status={\"9+\"}>9{\"+\"}</span>;",
            "  return <span data-status={\"10+\"}>9{\"+\"}</span>;",
            "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
        (
            "  return <b>9+</b>;",
            "  return <b>9&#43;</b>;",
            "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
        // A child from another file.
        (
            "  return <span><Legend />{n > 9 ? \"9+\" : String(n)}</span>;",
            "  return <span><Legend />{n > 9 ? \"10+\" : String(n)}</span>;",
            "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
    ] {
        assert_ne!(class_of(old, new, &file("", body))?, "exposed", "{new}");
    }
    Ok(())
}

/// The class of the changed label line when the test mocks the hook to return
/// `count` items. The hook, the label component and the setup mock are in
/// other files.
fn cart_class(count: usize, shown: &str) -> Result<String, String> {
    let line = |many: &str| format!("  return <b>{{n > 1 ? t(\"{many}\") : t(\"one\")}}</b>;");
    let test = format!(
        r#"import {{ screen }} from "@testing-library/react";
import {{ beforeEach, describe, expect, it, vi }} from "vitest";
import {{ renderWithUnit }} from "@/test/render";
const {{ useCart }} = vi.hoisted(() => ({{ useCart: vi.fn() }}));
vi.mock("@/api/cart", () => ({{ default: useCart }}));
import {{ Cart }} from "./Cart";
describe("Cart", () => {{
  beforeEach(() => {{ vi.clearAllMocks(); }});
  it("shows the count", () => {{
    useCart.mockReturnValue({{ data: {{ count: {count} }} }});
    renderWithUnit(<Cart />);
    expect(screen.getByText("{shown}")).toBeInTheDocument();
  }});
}});
"#
    );
    let report = check(
        &[
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
            ),
            (
                "vitest.config.ts",
                "export default { test: { environment: 'jsdom', setupFiles: ['./setup.ts'] } };\n",
            ),
            (
                "setup.ts",
                "import { vi } from 'vitest';\nvi.mock('i18n', () => ({ useTranslation: () => ({ t: (key) => key }) }));\n",
            ),
            (
                "src/api/cart.ts",
                "export default function useCart() { return globalThis.cart; }\n",
            ),
            (
                "src/test/unit.ts",
                "import { createContext } from \"react\";\nexport const Unit = createContext(\"\");\n",
            ),
            (
                "src/test/render.tsx",
                "import { render } from \"@testing-library/react\";\nimport { Unit } from \"./unit\";\nexport function renderWithUnit(ui) {\n  return render(ui, { wrapper: ({ children }) => <Unit.Provider value=\"pcs\">{children}</Unit.Provider> });\n}\n",
            ),
            ("src/Cart.test.tsx", &test),
        ],
        "src/Cart.tsx",
        &format!(
            "import {{ useTranslation }} from \"i18n\";\nimport useCart from \"@/api/cart\";\nexport function Cart() {{\n  const {{ t }} = useTranslation();\n  const n = useCart().data.count;\n{}\n}}\n",
            line("several")
        ),
        &format!("@@ -6 +6 @@\n-{}\n+{}\n", line("many"), line("several")),
    )?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

#[test]
fn a_mocked_hook_and_the_files_of_the_project_are_followed() -> Result<(), String> {
    assert_eq!(cart_class(2, "several")?, "exposed");
    // The mocked result renders the arm that did not change.
    assert_ne!(cart_class(1, "one")?, "exposed");
    Ok(())
}

/// #20694: the edit marked `-` (deleted) or `+` (added) is all that changed.
fn one_line_class(marked: &str, body: &str) -> Result<String, String> {
    let lines: Vec<&str> = marked.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.starts_with(['-', '+']))
        .ok_or("no marked line")?;
    let added = lines[at].starts_with('+');
    let mut now: Vec<&str> = lines.clone();
    if added {
        now[at] = &lines[at][1..];
    } else {
        now.remove(at);
    }
    let (old, new) = (3 - usize::from(added), 2 + usize::from(added));
    let hunk = format!(
        "@@ -{at},{old} +{at},{new} @@\n {}\n{}\n {}\n",
        lines[at - 1],
        lines[at],
        lines[at + 1]
    );
    let test = format!(
        "import {{ render, renderHook, screen }} from \"@testing-library/react\";\nimport {{ expect, test }} from \"vitest\";\nimport {{ X }} from \"./X\";\nimport {{ store }} from \"./store\";\ntest(\"works\", () => {{\n{body}\n}});\n"
    );
    let report = check(
        &[
            ("src/store.ts", "export const store = new Set<string>();\n"),
            ("src/X.test.tsx", &test),
        ],
        "src/X.tsx",
        &format!("{}\n", now.join("\n")),
        &hunk,
    )?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const CLEANUP: &str = "import { useEffect } from \"react\";
import { store } from \"./store\";
export function X(name: string) {
  useEffect(() => {
    store.add(name);
    return () => {
-      store.delete(name);
    };
  }, [name]);
  return { items: [name] };
}";
const GUARD: &str = "export function X({ n }: { n: number }) {
-  if (n < 0) return null;
  return <b>{n}</b>;
}";
const DISABLED: &str = "export function X({ n }: { n: number }) {
  return (
    <button
+      disabled={n > 3}
    >
      {n}
    </button>
  );
}";

/// Vitest runs each test on both versions: the first one of a pair fails on
/// one of them, the second passes on both.
#[test]
fn one_added_or_deleted_line_is_read_on_both_versions() -> Result<(), String> {
    for (marked, seen, missed) in [
        (
            CLEANUP.to_string(),
            "  const { unmount } = renderHook(() => X(\"a\"));\n  unmount();\n  expect(store.has(\"a\")).toBe(false);",
            "  const { result } = renderHook(() => X(\"a\"));\n  expect(result.current.items).toEqual([\"a\"]);",
        ),
        (
            GUARD.to_string(),
            "  render(<X n={-1} />);\n  expect(screen.queryByText(\"-1\")).toBeNull();",
            "  render(<X n={3} />);\n  expect(screen.getByText(\"3\").textContent).toBe(\"3\");",
        ),
        (
            GUARD.replace("\n-", "\n+"),
            "  render(<X n={-1} />);\n  expect(screen.queryByText(\"-1\")).toBeNull();",
            "  render(<X n={3} />);\n  expect(screen.getByText(\"3\").textContent).toBe(\"3\");",
        ),
        (
            DISABLED.to_string(),
            "  render(<X n={4} />);\n  expect(screen.getByRole(\"button\")).toBeDisabled();",
            "  render(<X n={2} />);\n  expect(screen.getByRole(\"button\")).not.toBeDisabled();",
        ),
    ] {
        assert_eq!(one_line_class(&marked, seen)?, "exposed", "{marked}");
        assert_eq!(
            one_line_class(&marked, missed)?,
            "weakly_exposed",
            "{marked}"
        );
    }
    Ok(())
}
