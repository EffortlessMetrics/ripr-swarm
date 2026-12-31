//! RIPR-SPEC-0243 rule 21d / #20700: a changed owner that a test reaches only
//! through a `.vue` or `.svelte` component reads unknown on an incomplete run,
//! never a complete "no test path". Every row is driven through the built
//! binary.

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
/// `src/label.ts`, with `files` as the rest of the project. An empty
/// `package.json` in `files` leaves the root without one.
fn report(files: &[(&str, &str)], label: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = label
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = label.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-unread-component-{}-{}",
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
        r#"{"type":"module","devDependencies":{"vitest":"*","vue":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    if files.contains(&("package.json", "")) {
        fs::remove_file(root.join("package.json")).map_err(|error| error.to_string())?;
    }
    write_file(
        root,
        "src/label.ts",
        &label.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/label.ts b/src/label.ts\n--- a/src/label.ts\n+++ b/src/label.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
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

/// The finding is unknown and names `component`, and so does the run's one
/// limitation.
fn assert_unknown_through(report: &Value, component: &str) {
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding["missing"].to_string().contains(component),
        "{finding}"
    );
    assert_eq!(
        finding["related_tests"].as_array().map(Vec::len),
        Some(0),
        "no test is related and none is credited: {finding}"
    );
    let next = finding["recommended_next_step"].to_string();
    assert!(
        next.contains("component file ripr does not read") && !next.contains("add a test that"),
        "{next}"
    );
    let outcome = &report["analysis_outcome"];
    assert_eq!(outcome["analysis_complete"], false, "{outcome}");
    let limitations = outcome["outcome"]["limitations"].to_string();
    assert!(
        limitations.contains("typescript_unread_component_route")
            && limitations.contains(component),
        "{outcome}"
    );
}

fn assert_class_on_a_complete_run(report: &Value, class: &str) {
    assert_eq!(report["findings"][0]["classification"], class, "{report}");
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], true,
        "{report}"
    );
}

const LABEL: &str = "export function formatLabel(count: number): string {
  return count > 1 ? `${count} items` : `${count} item`
}
";

const COUNTER: &str = "<script setup lang=\"ts\">
import { computed } from 'vue'
import { formatLabel } from './label'

const props = defineProps<{ count: number }>()
const label = computed(() => formatLabel(props.count))
</script>

<template>
  <p class=\"label\">{{ label }}</p>
</template>
";

const MOUNT: &str = "import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import Counter from '../src/Counter.vue'

it('renders one item', () => {
  expect(mount(Counter, { props: { count: 1 } }).text()).toBe('1 item')
})
";

#[test]
fn an_owner_only_a_mounted_component_imports_reads_unknown() -> Result<(), String> {
    let report = report(
        &[
            ("src/Counter.vue", COUNTER),
            ("test/Counter.test.ts", MOUNT),
        ],
        LABEL,
        "count > 1",
        "count >= 1",
    )?;
    assert_unknown_through(&report, "src/Counter.vue");
    Ok(())
}

#[test]
fn a_svelte_component_is_a_route_too() -> Result<(), String> {
    let report = report(
        &[
            (
                "src/greet.svelte",
                "<script lang=\"ts\">\n  import { formatLabel } from './label.js'\n  let { count } = $props()\n</script>\n\n<p>{formatLabel(count)}</p>\n",
            ),
            (
                "src/greet.test.js",
                "import { render, screen } from '@testing-library/svelte'\nimport { expect, test } from 'vitest'\nimport Subject from './greet.svelte'\n\ntest('greets', () => {\n  render(Subject, { count: 1 })\n  expect(screen.getByText('1 item')).toBeTruthy()\n})\n",
            ),
        ],
        LABEL,
        "count > 1",
        "count >= 1",
    )?;
    assert_unknown_through(&report, "src/greet.svelte");
    Ok(())
}

#[test]
fn a_route_through_a_barrel_an_alias_and_a_composable_is_followed() -> Result<(), String> {
    let component = COUNTER
        .replace(
            "{ formatLabel } from './label'",
            "{ useLabel } from '@/useLabel'",
        )
        .replace("formatLabel(", "useLabel(");
    let mount = MOUNT.replace(
        "import Counter from '../src/Counter.vue'",
        "import { Counter } from '../src'",
    );
    let report = report(
        &[
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
            ),
            (
                "src/index.ts",
                "export { default as Counter } from '@/Counter.vue'\n",
            ),
            (
                "src/useLabel.ts",
                "import { formatLabel } from './label'\n\nexport const useLabel = (n: number) => ({ text: formatLabel(n) }).text\n",
            ),
            ("src/Counter.vue", &component),
            ("test/Counter.test.ts", &mount),
        ],
        LABEL,
        "count > 1",
        "count >= 1",
    )?;
    assert_unknown_through(&report, "src/Counter.vue");
    Ok(())
}

#[test]
fn a_component_no_test_loads_keeps_the_confident_negative() -> Result<(), String> {
    let other = MOUNT.replace("Counter.vue", "Other.vue");
    let report = report(
        &[
            ("src/Counter.vue", COUNTER),
            (
                "src/Other.vue",
                "<template>\n  <p>1 item</p>\n</template>\n",
            ),
            ("test/Other.test.ts", &other),
        ],
        LABEL,
        "count > 1",
        "count >= 1",
    )?;
    assert_class_on_a_complete_run(&report, "no_static_path");
    Ok(())
}

#[test]
fn an_export_the_component_does_not_import_keeps_the_confident_negative() -> Result<(), String> {
    let label =
        format!("{LABEL}\nexport function other(n: number): number {{\n  return n + 1\n}}\n");
    let report = report(
        &[
            ("src/Counter.vue", COUNTER),
            ("test/Counter.test.ts", MOUNT),
        ],
        &label,
        "n + 1",
        "n + 2",
    )?;
    assert_class_on_a_complete_run(&report, "no_static_path");
    Ok(())
}

#[test]
fn a_directly_tested_owner_keeps_its_verdict() -> Result<(), String> {
    let report = report(
        &[
            ("src/Counter.vue", COUNTER),
            ("test/Counter.test.ts", MOUNT),
            (
                "test/label.test.ts",
                "import { expect, it } from 'vitest'\nimport { formatLabel } from '../src/label'\n\nit('labels one', () => {\n  expect(formatLabel(1)).toBe('1 item')\n})\n",
            ),
        ],
        LABEL,
        "count > 1",
        "count >= 1",
    )?;
    assert_class_on_a_complete_run(&report, "exposed");
    Ok(())
}

const CACHE: &str =
    "export class Cache {\n  canRun(count: number): boolean {\n    return count > 0;\n  }\n}\n";
const CLIENT: &str = "import { Cache } from './label';\nexport const makeClient = () => {\n  const parts = { cache: new Cache() };\n  return (count: number) => Object.values(parts).map((part) => part['can' + 'Run'](count));\n};\n";
const CLIENT_TEST: &str = "import { expect, it } from 'vitest';\nimport { makeClient } from '../src/client';\nit('runs', () => {\n  expect(makeClient()(1)).toEqual([true]);\n});\n";

const TYPE_ONLY_TEST: &str = "import type { Cache } from '../src/label';\nimport { expect, it } from 'vitest';\nit('adds', () => {\n  const none: Cache | undefined = undefined;\n  expect(none).toBeUndefined();\n});\n";

/// A monorepo: `src/label.ts` is in the root package, and `packages/vue`
/// mounts a component that uses it.
fn with_an_adapter_package<'a>(own: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut files = vec![
        ("src/client.ts", CLIENT),
        ("packages/vue/package.json", r#"{"name":"vue-adapter"}"#),
        (
            "packages/vue/Badge.vue",
            "<script setup lang=\"ts\">\nimport { makeClient } from '../../src/client'\nconst run = makeClient()\n</script>\n<template><p>{{ run(1) }}</p></template>\n",
        ),
        (
            "packages/vue/Badge.test.ts",
            "import { mount } from '@vue/test-utils';\nimport { expect, it } from 'vitest';\nimport Badge from './Badge.vue';\nit('shows', () => {\n  expect(mount(Badge).text()).toBe('true');\n});\n",
        ),
    ];
    files.extend_from_slice(own);
    files
}

/// TanStack Query: a change in `query-core` was answered with a test of
/// `svelte-query` (#22896).
#[test]
fn a_test_of_the_owners_package_is_named_before_another_packages_component() -> Result<(), String> {
    for (own, named) in [
        (
            &[("test/label.test.ts", CLIENT_TEST)][..],
            "test/label.test.ts",
        ),
        (
            &[("test/client.test.ts", CLIENT_TEST)],
            "test/client.test.ts",
        ),
        (
            &[
                ("test/client.test.ts", CLIENT_TEST),
                ("test/label.adapter.test.ts", CLIENT_TEST),
                ("test/label.test-d.ts", CLIENT_TEST),
                ("test/label.test.ts", CLIENT_TEST),
            ],
            "test/label.test.ts",
        ),
        // Only a file that runs the import counts, whatever its name.
        (
            &[
                ("test/client.test.ts", CLIENT_TEST),
                ("test/label.test.ts", TYPE_ONLY_TEST),
            ],
            "test/client.test.ts",
        ),
        (
            &[(
                "test/other.test.ts",
                "import '../src/label';\nimport { expect, it } from 'vitest';\nit('adds', () => {\n  expect(1 + 1).toBe(2);\n});\n",
            )],
            "test/other.test.ts",
        ),
    ] {
        let report = report(&with_an_adapter_package(own), CACHE, "> 0", ">= 0")?;
        let finding = &report["findings"][0];
        // The component on the other route is still unread.
        assert_unknown_through(&report, "packages/vue/Badge.vue");
        assert!(
            finding["missing"][0]
                .to_string()
                .contains(&format!("`{named}` loads `src/label.ts`")),
            "{finding}"
        );
        assert!(
            finding["recommended_next_step"]
                .to_string()
                .contains(&format!("`{named}` is a test of this package")),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn the_component_is_named_when_no_own_test_loads_the_file() -> Result<(), String> {
    let adds =
        "import { expect, it } from 'vitest';\nit('adds', () => {\n  expect(1 + 1).toBe(2);\n});\n";
    let inline_type = TYPE_ONLY_TEST.replace("import type { Cache }", "import { type Cache }");
    let commented = format!("// import {{ Cache }} from '../src/label';\n{adds}");
    let quoted = adds.replace(
        "expect(1 + 1).toBe(2)",
        "expect('../src/label').toBeTruthy()",
    );
    let mocks_the_file =
        format!("vi.mock('../src/label', () => ({{ Cache: class {{}} }}));\n{CLIENT_TEST}");
    let mocks_on_the_way = format!(
        "vi.mock('../src/client', () => ({{ makeClient: () => () => [true] }}));\n{CLIENT_TEST}"
    );
    for (path, own) in [
        ("test/label.test.ts", adds),
        // A mocked module does not run, nor does what only it loads.
        ("test/label.test.ts", &mocks_the_file),
        ("test/label.test.ts", &mocks_on_the_way),
        ("test/label.test.ts", TYPE_ONLY_TEST),
        ("test/label.test.ts", &inline_type),
        ("test/label.test.ts", &commented),
        ("test/label.test.ts", &quoted),
        ("test/label.test-d.ts", CLIENT_TEST),
    ] {
        let report = report(
            &with_an_adapter_package(&[(path, own)]),
            CACHE,
            "> 0",
            ">= 0",
        )?;
        assert_unknown_through(&report, "packages/vue/Badge.vue");
        let finding = &report["findings"][0];
        assert!(
            finding["missing"][0]
                .to_string()
                .contains("`packages/vue/Badge.test.ts` loads `packages/vue/Badge.vue`"),
            "{finding}"
        );
        assert!(!finding.to_string().contains(path), "{finding}");
    }
    Ok(())
}

#[test]
fn a_test_outside_every_package_is_no_test_of_this_package() -> Result<(), String> {
    let own = [
        ("package.json", ""),
        ("src/package.json", r#"{"name":"core"}"#),
        ("test/label.test.ts", CLIENT_TEST),
    ];
    let report = report(&with_an_adapter_package(&own), CACHE, "> 0", ">= 0")?;
    assert_unknown_through(&report, "packages/vue/Badge.vue");
    let finding = &report["findings"][0];
    assert!(
        finding["missing"][0]
            .to_string()
            .contains("`packages/vue/Badge.test.ts` loads `packages/vue/Badge.vue`"),
        "{finding}"
    );
    assert!(
        !finding.to_string().contains("test/label.test.ts"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_test_with_a_mock_is_named_when_it_still_runs_the_file() -> Result<(), String> {
    let elsewhere = format!("vi.mock('../src/other', () => ({{}}));\n{CLIENT_TEST}");
    let own = [
        ("src/other.ts", "export const other = 1;\n"),
        ("test/label.test.ts", elsewhere.as_str()),
    ];
    let report = report(&with_an_adapter_package(&own), CACHE, "> 0", ">= 0")?;
    let finding = &report["findings"][0];
    assert!(
        finding["missing"][0]
            .to_string()
            .contains("`test/label.test.ts` loads `src/label.ts`"),
        "{finding}"
    );
    Ok(())
}
