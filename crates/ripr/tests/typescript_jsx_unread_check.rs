//! #17571: a related test that checks the result with a matcher or a page
//! query ripr does not read leaves the finding unknown and is named, instead
//! of a gap. Every row is driven through the built binary.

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
        "ripr-ts-unread-check-{}-{}",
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

/// The only finding for `cents / 100` becoming `cents / 1000` in a component,
/// with `body` as its one test.
fn finding(body: &str) -> Result<Value, String> {
    let test = format!(
        "import {{ render, screen }} from '@testing-library/react';\nimport {{ expect, it }} from 'vitest';\nimport {{ Price }} from './Price';\nimport './setup';\nit('shows the price', () => {{\n  const view = render(<Price cents={{250}} />);\n{body}\n}});\n"
    );
    edit(
        "src/Price.tsx",
        "export function Price({ cents }: { cents: number }) {\n  const shown = (cents / 1000).toFixed(2);\n  return <b role=\"note\">{shown}</b>;\n}\n",
        "@@ -2 +2 @@\n-  const shown = (cents / 100).toFixed(2);\n+  const shown = (cents / 1000).toFixed(2);\n",
        ("src/Price.test.tsx", &test),
    )
}

fn edit(owner: &str, source: &str, hunk: &str, test: (&str, &str)) -> Result<Value, String> {
    let report = check(&[test], owner, source, hunk)?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

#[test]
fn an_unread_check_is_named_and_leaves_the_finding_unknown() -> Result<(), String> {
    for (body, called) in [
        (
            "  expect(screen.getByRole('note')).toHaveTextContent('2.50');",
            "toHaveTextContent",
        ),
        (
            "  expect(screen.queryByText('0.25')).not.toBeInTheDocument();",
            "toBeInTheDocument",
        ),
        (
            "  expect(screen.getByText('2.50')).toBeTruthy();",
            "getByText",
        ),
        (
            "  const note = view.getByText('2.50');\n  expect(note).toBeDefined();",
            "getByText",
        ),
        (
            "  expect(screen.getAllByText('2.50')).toHaveLength(1);",
            "getAllByText",
        ),
    ] {
        let finding = finding(body)?;
        assert_eq!(finding["classification"], "static_unknown", "{body}");
        let missing = finding["missing"][0].as_str().unwrap_or_default();
        assert!(
            missing.contains("`shows the price` (src/Price.test.tsx:")
                && missing.contains(&format!("with `{called}`. ripr does not read")),
            "{body}: {missing}"
        );
        let next = finding["recommended_next_step"]
            .as_str()
            .unwrap_or_default();
        assert!(
            next.contains(&format!("`{called}` at src/Price.test.tsx:")),
            "{next}"
        );
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
    }
    Ok(())
}

/// The page calls the callback that the test passes in.
#[test]
fn a_callback_the_component_calls_is_an_unread_check() -> Result<(), String> {
    let finding = edit(
        "src/Pick.tsx",
        "export function Pick({ id, onPick }: { id: number; onPick: (id: number) => void }) {\n  return <button key={crypto.randomUUID()} onClick={() => onPick(id + 1)}>Pick</button>;\n}\n",
        "@@ -2 +2 @@\n-  return <button key={crypto.randomUUID()} onClick={() => onPick(id)}>Pick</button>;\n+  return <button key={crypto.randomUUID()} onClick={() => onPick(id + 1)}>Pick</button>;\n",
        (
            "src/Pick.test.tsx",
            "import { fireEvent, render, screen } from '@testing-library/react';\nimport { expect, it, vi } from 'vitest';\nimport { Pick } from './Pick';\nit('picks', () => {\n  const onPick = vi.fn();\n  render(<Pick id={4} onPick={onPick} />);\n  fireEvent.click(screen.getByRole('button'));\n  expect(onPick).toHaveBeenCalledWith(4);\n});\n",
        ),
    )?;
    assert_eq!(finding["classification"], "static_unknown");
    let missing = finding["missing"][0].as_str().unwrap_or_default();
    assert!(
        missing.starts_with("The related test `picks` (src/Pick.test.tsx:8) checks `Pick` with `toHaveBeenCalledWith`."),
        "{missing}"
    );
    Ok(())
}

#[test]
fn a_check_that_ripr_reads_keeps_its_verdict() -> Result<(), String> {
    for (body, class) in [
        ("  expect(view).toBeTruthy();", "weakly_exposed"),
        (
            "  expect(view.container.innerHTML).toContain('b');",
            "weakly_exposed",
        ),
        (
            "  const forgetBy = view.container;\n  expect(forgetBy).toBeDefined();",
            "weakly_exposed",
        ),
    ] {
        assert_eq!(finding(body)?["classification"], class, "{body}");
    }
    Ok(())
}

/// No related call passes the changed boundary, so the gap stands whatever the
/// matcher reads.
#[test]
fn a_missed_boundary_stays_a_gap() -> Result<(), String> {
    for (input, class) in [("5", "weakly_exposed"), ("10", "static_unknown")] {
        let test = format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ fee }} from './fee';\nit('charges', () => {{\n  expect(fee({input})).toBeCloseToFee(1);\n}});\n"
        );
        let finding = edit(
            "src/fee.ts",
            "export function fee(total: number): number {\n  if (total >= 10) {\n    return 0;\n  }\n  return 1;\n}\n",
            "@@ -2 +2 @@\n-  if (total > 10) {\n+  if (total >= 10) {\n",
            ("src/fee.test.ts", &test),
        )?;
        assert_eq!(finding["classification"], class, "fee({input})");
    }
    Ok(())
}

/// `getById` or `findByEmail` is a project's own lookup and no page query. A
/// weak check on it, on the changed function or beside it, keeps the gap.
#[test]
fn a_lookup_with_a_query_like_name_keeps_the_gap() -> Result<(), String> {
    for name in [
        "getById",
        "findByEmail",
        "queryByName",
        "getAllByTeam",
        "getByText",
    ] {
        let test = format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ {name} }} from './lookup';\nit('finds', () => {{\n  expect({name}(1)).toBeTruthy();\n}});\n"
        );
        let source =
            format!("export function {name}(id: number): number {{\n  return id * 100 + 2;\n}}\n");
        let finding = edit(
            "src/lookup.ts",
            &source,
            "@@ -2 +2 @@\n-  return id * 100 + 1;\n+  return id * 100 + 2;\n",
            ("src/lookup.test.ts", &test),
        )?;
        assert_eq!(finding["classification"], "weakly_exposed", "{name}");
    }
    let beside = edit(
        "src/total.ts",
        "export function total(repo: { getById(id: number): number }, id: number): number {\n  return repo.getById(id) * 3;\n}\n",
        "@@ -2 +2 @@\n-  return repo.getById(id) * 2;\n+  return repo.getById(id) * 3;\n",
        (
            "src/total.test.ts",
            "import { expect, it } from 'vitest';\nimport { total } from './total';\nit('adds up', () => {\n  const repo = { getById: (id: number) => id };\n  expect(total(repo, 1)).toBeGreaterThan(0);\n  expect(repo.getById(1)).toBeDefined();\n});\n",
        ),
    )?;
    assert_eq!(beside["classification"], "weakly_exposed");
    Ok(())
}

/// The only finding for `n * 2` becoming `n * 3` in `total`, with `body` as
/// its one test.
fn total_finding(body: &str) -> Result<Value, String> {
    let test = format!(
        "import {{ expect, it, vi }} from 'vitest';\nimport {{ other, total }} from './total';\nit('adds up', () => {{\n{body}\n}});\n"
    );
    edit(
        "src/total.ts",
        "export function total(n: number): number {\n  return n * 3;\n}\nexport function other(n: number): number {\n  return n + 1;\n}\n",
        "@@ -2 +2 @@\n-  return n * 2;\n+  return n * 3;\n",
        ("src/total.test.ts", &test),
    )
}

/// A check that ripr cannot read says something about the change only when it
/// may see the changed function.
#[test]
fn an_unread_check_of_something_else_keeps_the_gap() -> Result<(), String> {
    for (body, class) in [
        (
            "  expect(total(2)).toBeGreaterThan(0);\n  expect('x').toBeTypeOf('string');",
            "weakly_exposed",
        ),
        (
            "  expect(total(2)).toBeTruthy();\n  expect(other(1)).toBeTypeOf('number');",
            "weakly_exposed",
        ),
        (
            "  const n = 2;\n  expect(n).toBeTypeOf('number');\n  expect(total(n)).toBeGreaterThan(0);",
            "weakly_exposed",
        ),
        (
            "  const store = { getByTitle: (t: string) => ({ t }) };\n  expect(total(2)).toBeGreaterThan(1);\n  expect(store.getByTitle('a')).toBeDefined();",
            "weakly_exposed",
        ),
        (
            "  const books = { getByTitle: (t: string) => ({ price: total(2) }) };\n  expect(books.getByTitle('Dune').price).toBeGreaterThan(0);",
            "weakly_exposed",
        ),
        (
            "  expect(total('getByText(x)'.length)).toBeTruthy();",
            "weakly_exposed",
        ),
        // The closest checks that do read `total`.
        ("  expect(total(2)).toBeTypeOf('number');", "static_unknown"),
        (
            "  const sum = total(2);\n  const parts = { sum };\n  expect(parts).toBeTypeOf('object');",
            "static_unknown",
        ),
        (
            "  const sums: number[] = [];\n  sums.push(total(2));\n  expect(sums).toBeTypeOf('object');",
            "static_unknown",
        ),
        (
            "  let sum;\n  sum = total(2);\n  expect(6).toBeCloseToFee(sum);",
            "static_unknown",
        ),
        // Both checks look at `6`; only the first one is given `sum`.
        (
            "  const sum = total(2);\n  expect(6).toBeCloseToFee(sum);\n  expect(6).toBeGreaterThan(0);",
            "static_unknown",
        ),
    ] {
        assert_eq!(total_finding(body)?["classification"], class, "{body}");
    }
    Ok(())
}

/// Another module's function of the same name is not the changed one.
#[test]
fn a_check_of_another_modules_function_keeps_the_gap() -> Result<(), String> {
    let imported = |from: &str| {
        format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ total }} from './total';\nimport {{ total as second }} from '{from}';\nit('adds up', () => {{\n  expect(total(2)).toBeGreaterThan(0);\n  expect(second(2)).toBeTypeOf('number');\n}});\n"
        )
    };
    for (from, class) in [("./other", "weakly_exposed"), ("./total", "static_unknown")] {
        let report = check(
            &[
                ("src/total.test.ts", &imported(from)),
                (
                    "src/other.ts",
                    "export function total(n: number): number {\n  return n;\n}\n",
                ),
            ],
            "src/total.ts",
            "export function total(n: number): number {\n  return n * 3;\n}\n",
            "@@ -2 +2 @@\n-  return n * 2;\n+  return n * 3;\n",
        )?;
        assert_eq!(report["findings"][0]["classification"], class, "{from}");
    }
    Ok(())
}

/// A page query looks at the component once the test has rendered it, and a
/// mock says something about it once the test has passed it in.
#[test]
fn an_unread_check_needs_the_component_on_the_page() -> Result<(), String> {
    let source = "export function Pick({ id, onPick }: { id: number; onPick?: (id: number) => void }) {\n  return <button onClick={() => onPick?.(id + 1)}>Pick</button>;\n}\nexport function Legend() {\n  return <i title=\"legend\">Legend</i>;\n}\n";
    for (body, class) in [
        (
            "  render(<Legend />);\n  expect(screen.getByText('Legend')).toBeInTheDocument();\n  render(<Pick id={4} />);",
            "weakly_exposed",
        ),
        (
            "  const warn = vi.fn();\n  warn(1);\n  render(<Pick id={4} />);\n  expect(warn).toHaveBeenCalledWith(1);",
            "weakly_exposed",
        ),
        (
            "  const store = { getByTitle: (t: string) => t };\n  render(<Pick id={4} />);\n  expect(store.getByTitle('x')).toBeTruthy();",
            "weakly_exposed",
        ),
        (
            // Worked out on both versions, here and in the next row: the button is there either way.
            "  render(<Pick id={4} />);\n  expect(screen.getByRole('button')).toBeInTheDocument();",
            "weakly_exposed",
        ),
        (
            "  render(<Pick id={4} />);\n  expect(screen.getByRole('button')).toBeSorted();",
            "static_unknown",
        ),
        (
            "  const { getByRole } = render(<Pick id={4} />);\n  expect(getByRole('button')).toBeTruthy();",
            "weakly_exposed",
        ),
        (
            "  const props = { id: 4, onPick: vi.fn() };\n  render(<Pick {...props} />);\n  expect(props.onPick).toHaveBeenCalledWith(4);",
            "static_unknown",
        ),
        (
            "  const seen: number[] = [];\n  render(<Pick id={4} onPick={(id) => seen.push(id)} />);\n  expect(seen).toBeSorted();",
            "static_unknown",
        ),
    ] {
        let test = format!(
            "import {{ render, screen }} from '@testing-library/react';\nimport {{ expect, it, vi }} from 'vitest';\nimport {{ Legend, Pick }} from './Pick';\nit('picks', () => {{\n{body}\n}});\n"
        );
        let finding = edit(
            "src/Pick.tsx",
            source,
            "@@ -2 +2 @@\n-  return <button onClick={() => onPick?.(id)}>Pick</button>;\n+  return <button onClick={() => onPick?.(id + 1)}>Pick</button>;\n",
            ("src/Pick.test.tsx", &test),
        )?;
        assert_eq!(finding["classification"], class, "{body}");
    }
    Ok(())
}

/// The gap of a missed boundary stands whatever the branches return, also
/// when a returned text spells the function's own name.
#[test]
fn a_missed_boundary_stays_a_gap_when_the_function_returns_text() -> Result<(), String> {
    for (input, class) in [("20", "weakly_exposed"), ("10", "static_unknown")] {
        let test = format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ big }} from './big';\nit('sizes', () => {{\n  expect(big({input})).toBeTypeOf('string');\n}});\n"
        );
        let finding = edit(
            "src/big.ts",
            "export function big(n: number): string {\n  if (n >= 10) {\n    return \"big\";\n  }\n  return \"small\";\n}\n",
            "@@ -2 +2 @@\n-  if (n > 10) {\n+  if (n >= 10) {\n",
            ("src/big.test.ts", &test),
        )?;
        assert_eq!(finding["classification"], class, "big({input})");
    }
    Ok(())
}

/// A query for a literal text that the edit adds or removes can be compared
/// with the edit, so the finding keeps its reading.
#[test]
fn a_query_for_the_changed_text_is_not_an_unread_check() -> Result<(), String> {
    for (query, class) in [
        ("getByText('9+')", "weakly_exposed"),
        // Worked out on both versions: `3` is on the page either way.
        ("getByText('3')", "weakly_exposed"),
        ("getByText(/9/)", "static_unknown"),
    ] {
        let test = format!(
            "import {{ render, screen }} from '@testing-library/react';\nimport {{ expect, it }} from 'vitest';\nimport {{ Badge }} from './Badge';\nit('counts', () => {{\n  render(<Badge n={{3}} />);\n  expect(screen.{query}).toBeInTheDocument();\n}});\n"
        );
        let finding = edit(
            "src/Badge.tsx",
            "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n}\n",
            "@@ -2 +2 @@\n-  return <span>{n > 9 ? \"9+\" : String(n)}</span>;\n+  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n",
            ("src/Badge.test.tsx", &test),
        )?;
        assert_eq!(finding["classification"], class, "{query}");
    }
    Ok(())
}

/// A page says something about a changed helper only when a component that
/// calls the helper is on it.
#[test]
fn a_page_without_the_changed_helper_is_no_check_of_it() -> Result<(), String> {
    for (component, class) in [("Legend", "weakly_exposed"), ("Sum", "static_unknown")] {
        let test = format!(
            "import {{ render, screen }} from '@testing-library/react';\nimport {{ expect, it }} from 'vitest';\nimport {{ Legend, Sum, total }} from './total';\nit('adds up', () => {{\n  expect(total(2)).toBeGreaterThan(0);\n  render(<{component} />);\n  expect(screen.getByRole('note')).toBeSorted();\n}});\n"
        );
        let finding = edit(
            "src/total.tsx",
            "export function total(n: number): number {\n  return n * 3;\n}\nexport function Sum() {\n  return <b role=\"note\">{total(2)}</b>;\n}\nexport function Legend() {\n  return <i role=\"note\">Legend</i>;\n}\n",
            "@@ -2 +2 @@\n-  return n * 2;\n+  return n * 3;\n",
            ("src/total.test.tsx", &test),
        )?;
        assert_eq!(finding["classification"], class, "{component}");
    }
    Ok(())
}
