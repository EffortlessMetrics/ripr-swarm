//! A changed constant or default argument is credited through the index file
//! of its package as through the file that declares it (#23616).
#![cfg(feature = "lang-typescript")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PACKAGE_A: &str = r#"{"name":"@x/a","version":"1.0.0","type":"module","exports":{".":"./src/index.ts"},"scripts":{"test":"vitest run"},"devDependencies":{"vitest":"3.0.0"}}"#;
const PACKAGE_B: &str = r#"{"name":"@x/b","version":"1.0.0","type":"module","scripts":{"test":"vitest run"},"dependencies":{"@x/a":"workspace:*"},"devDependencies":{"vitest":"3.0.0"}}"#;
const ROOT: &str = r#"{"name":"r","private":true,"workspaces":["packages/*"]}"#;

/// The classes of the edit of the one `5` in `source`
/// (`packages/a/src/m.ts`) to `6`.
fn classes(source: &str, index: &str, test_file: &str, test: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-value-through-index-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = source
        .lines()
        .position(|line| line.contains('5'))
        .ok_or("no changed line")?;
    let changed = source.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "--- a/packages/a/src/m.ts\n+++ b/packages/a/src/m.ts\n@@ -{0} +{0} @@\n-{changed}\n+{1}\n",
        line + 1,
        changed.replace('5', "6")
    );
    for (name, text) in [
        ("package.json", ROOT),
        ("packages/a/package.json", PACKAGE_A),
        ("packages/a/src/m.ts", source.replace('5', "6").as_str()),
        ("packages/a/src/index.ts", index),
        (
            "packages/a/src/other.ts",
            "export const LIMIT = 5;\nexport const MAX = 5;\n",
        ),
        ("packages/b/package.json", PACKAGE_B),
        ("packages/b/src/z.ts", "export const z = 1;\n"),
        (test_file, test),
        ("change.diff", diff.as_str()),
    ] {
        let path = scratch.0.join(name);
        let folder = path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .filter(|findings| !findings.is_empty())
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .map(|finding| {
            finding["classification"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "no classification".to_string())
        })
        .collect()
}

const LIMIT: &str = "export const LIMIT = 5;\n";
const DEFAULT: &str = "export function f(n = 5) {\n  return n;\n}\n";
const STAR: &str = "export * from './m';\n";
const IN_A: &str = "packages/a/test/m.test.ts";
const IN_B: &str = "packages/b/test/m.test.ts";

fn test_of(name: &str, from: &str, body: &str) -> String {
    format!(
        "import {{ test, expect, vi }} from 'vitest';\nimport {{ {name} }} from '{from}';\n\n{body}"
    )
}

#[test]
fn a_value_tested_through_the_package_index_is_credited() -> Result<(), String> {
    let limit = "test('limit', () => {\n  expect(LIMIT).toBe(5);\n});\n";
    let omitted = "test('omitted', () => {\n  expect(f()).toBe(5);\n});\n";
    let mut lost = Vec::new();
    for (source, name, body) in [(LIMIT, "LIMIT", limit), (DEFAULT, "f", omitted)] {
        for (from, test_file) in [
            ("../src/m", IN_A),
            ("../src", IN_A),
            ("@x/a", IN_A),
            ("@x/a", IN_B),
        ] {
            let found = classes(source, STAR, test_file, &test_of(name, from, body))?;
            if found.iter().any(|class| class != "exposed") {
                lost.push((name, from, test_file, found));
            }
        }
    }
    let renamed = "test('limit', () => {\n  expect(MAX).toBe(5);\n});\n";
    let found = classes(
        LIMIT,
        "export { LIMIT as MAX } from './m';\n",
        IN_A,
        &test_of("MAX", "../src", renamed),
    )?;
    if found.iter().any(|class| class != "exposed") {
        lost.push(("MAX", "../src", IN_A, found));
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn an_index_that_gives_another_value_lends_no_credit() -> Result<(), String> {
    let limit = "test('limit', () => {\n  expect(LIMIT).toBe(5);\n});\n";
    let mocked = "vi.mock('../src', () => ({ LIMIT: 5 }));\ntest('limit', () => {\n  expect(LIMIT).toBe(5);\n});\n";
    let mocked_file = "vi.mock('../src/m', () => ({ LIMIT: 5 }));\ntest('limit', () => {\n  expect(LIMIT).toBe(5);\n});\n";
    let local = "test('limit', () => {\n  const LIMIT = 5;\n  expect(LIMIT).toBe(5);\n});\n";
    let mut credited = Vec::new();
    for (case, index, body) in [
        (
            "the name of another file",
            "export * from './other';\n",
            limit,
        ),
        (
            "another value under the name",
            "export { MAX as LIMIT } from './other';\nexport { LIMIT as MAX } from './m';\n",
            limit,
        ),
        (
            "two files with the name",
            "export * from './m';\nexport * from './other';\n",
            limit,
        ),
        ("a mocked index", STAR, mocked),
        ("a mocked file behind the index", STAR, mocked_file),
        ("a local of the test", STAR, local),
    ] {
        let found = classes(LIMIT, index, IN_A, &test_of("LIMIT", "../src", body))?;
        if found.iter().any(|class| class == "exposed") {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
