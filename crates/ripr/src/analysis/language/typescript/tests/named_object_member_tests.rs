//! RIPR-SPEC-0243 rule 5 (#22827): `import { api }` of
//! `export const api = { run }` calls `run` as `api.run(..)`. The rules that
//! keep a default object's members from being replaced unseen hold here too.

use super::*;

const RUN: &str = "function run(x: number): number {\n  return x + 1;\n}\n";
const USE: &str = "import { it, expect, vi } from 'vitest';\nimport { api } from '../src/f';\n\nit('runs', () => {\n  expect(api.run(1)).toBe(2);\n});\n";

fn class_of(label: &str, module: &str, test: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/f.ts"), &format!("{RUN}{module}"))?;
    ts_write_file(&root.join("tests/f.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/f.ts", &[(2, "  return x + 1;")])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let findings = result?.findings;
    let finding = findings.into_iter().find(|finding| {
        let owner = finding.probe.owner.as_ref();
        owner.is_some_and(|owner| owner.0.ends_with("::run"))
    });
    finding
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding for `run`"))
}

#[test]
fn a_call_through_an_exported_object_credits_its_function() -> Result<(), String> {
    for (label, module, test) in [
        (
            "shorthand",
            "export const api = { run };\n",
            USE.to_string(),
        ),
        (
            "as-const",
            "export const api = { run } as const;\n",
            USE.to_string(),
        ),
        (
            "listed",
            "const api = { run };\nexport { api as tools };\n",
            USE.replace("{ api }", "{ tools as api }"),
        ),
        (
            "beside-others",
            "function stop(): number {\n  return 0;\n}\nexport const api = { run, stop, name: 'api', make: () => ({}) };\n",
            USE.to_string(),
        ),
        (
            "beside-its-own-import",
            "export const api = { run };\nexport { run };\n",
            USE.replace("{ api }", "{ api, run }"),
        ),
    ] {
        assert_eq!(
            class_of(label, module, &test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn an_object_member_that_may_be_another_function_earns_no_credit() -> Result<(), String> {
    let plain = "export const api = { run };\n";
    for (label, module, test) in [
        (
            "renamed-key",
            "export const api = { go: run };\n",
            USE.replace("api.run", "api.go"),
        ),
        (
            "another-function",
            "export const api = { run: (x: number) => 2 };\n",
            USE.to_string(),
        ),
        (
            "module-writes-the-member",
            "export const api = { run };\napi.run = () => 2;\n",
            USE.to_string(),
        ),
        (
            "spread",
            "const more = { run: () => 2 };\nexport const api = { run, ...more };\n",
            USE.to_string(),
        ),
        (
            "sibling-writes-this",
            "export const api = { run, reset() { this.run = () => 2; } };\n",
            USE.replace("  expect", "  api.reset();\n  expect"),
        ),
        (
            "test-writes-the-member",
            plain,
            USE.replace("  expect", "  api.run = () => 2;\n  expect"),
        ),
        (
            "test-spies",
            plain,
            USE.replace(
                "  expect",
                "  vi.spyOn(api, 'run').mockReturnValue(2);\n  expect",
            ),
        ),
        (
            "test-writes-through-a-namespace",
            plain,
            USE.replace(
                "\n\nit('runs', () => {\n",
                "\nimport * as all from '../src/f';\n\nit('runs', () => {\n  all.api.run = () => 2;\n",
            ),
        ),
        (
            "shadowed",
            plain,
            USE.replace("  expect", "  const api = { run: () => 2 };\n  expect"),
        ),
        (
            "mocked",
            plain,
            USE.replace(
                "\n\nit(",
                "\nvi.mock('../src/f', () => ({ api: { run: () => 2 } }));\n\nit(",
            ),
        ),
    ] {
        assert_ne!(
            class_of(label, module, &test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
