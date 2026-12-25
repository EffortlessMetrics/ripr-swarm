//! A helper that runs only inside the function an exported function returns is
//! reached by a test that may run that function (#21371, RIPR-SPEC-0243).
//!
//! zustand's `persistImpl` returns the function that calls `toThenable`. Its
//! tests run both, and ripr called every changed line of `toThenable` a change
//! no test reaches.

#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const INNER: &str = "const inner = (value: number): number => {\n  return value + 1\n}\n";

/// The class and first missing line of the changed `return` in `inner`, when
/// `callers` follow it in `src/run.ts` and `body` is the only test's body.
fn change_with(from: &str, callers: &str, body: &str) -> Result<(ExposureClass, String), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-ts-returned-function-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    let source = format!("{INNER}{callers}");
    let test = format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ run }} from '../src/{from}'\n\nconst apply = (go: () => unknown) => go()\n\ntest('run', () => {{\n{body}}})\n"
    );
    for (path, text) in [
        ("package.json", "{\"name\":\"w\"}\n"),
        ("src/run.ts", source.as_str()),
        ("src/index.ts", "export { run } from './run'\n"),
        ("tests/run.test.ts", test.as_str()),
        (
            "diff.patch",
            "diff --git a/src/run.ts b/src/run.ts\nindex 1111111..2222222 100644\n--- a/src/run.ts\n+++ b/src/run.ts\n@@ -2,1 +2,1 @@\n-  return value + 2\n+  return value + 1\n",
        ),
    ] {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    match output.findings.as_slice() {
        [finding] => Ok((
            finding.class.clone(),
            finding.missing.first().cloned().unwrap_or_default(),
        )),
        findings => Err(format!("expected one finding, got {}", findings.len())),
    }
}

const RUN: &str = "export const run = (value: number) => () => inner(value)\n";

#[test]
fn a_test_that_may_run_the_returned_function_reaches_the_helper() -> Result<(), String> {
    let called = "  expect(run(2)()).toBe(3)\n";
    let rows = [
        (RUN, called),
        (
            "export function run(value: number) {\n  return function () {\n    return inner(value)\n  }\n}\n",
            called,
        ),
        // zustand: the work sits in a function inside the returned one, and
        // the export is a typed alias.
        (
            "const twice = (value: number) => inner(value)\nconst runImpl = (value: number) => () => {\n  const go = () => {\n    return twice(value)\n  }\n  return go()\n}\nexport const run = runImpl as unknown as (value: number) => () => number\n",
            called,
        ),
        (RUN, "  const go = run(2)\n  expect(go()).toBe(3)\n"),
        (RUN, "  expect(apply(run(2))).toBe(3)\n"),
        (RUN, "  expect(run(2)).not.toThrow()\n"),
        (
            RUN,
            "  expect(typeof run(2)).toBe('function')\n  expect(run(2)()).toBe(3)\n",
        ),
    ];
    // `src/index.ts` re-exports `run`, as zustand's `src/middleware.ts` does.
    for from in ["run", "index"] {
        for (callers, body) in rows {
            let (class, missing) = change_with(from, callers, body)?;
            assert_eq!(
                class,
                ExposureClass::StaticUnknown,
                "{from}: {callers}{body}"
            );
            assert!(
                missing.contains("only through callback or value-passing callers (`run"),
                "{from}: {callers}{body}{missing}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_test_that_never_runs_the_returned_function_does_not_reach_the_helper() -> Result<(), String> {
    let rows = [
        (RUN, "  expect(typeof run(2)).toBe('function')\n"),
        (RUN, "  expect(run(2)).toBeTypeOf('function')\n"),
        (
            RUN,
            "  const go = run(2)\n  expect(typeof go).toBe('function')\n  expect(go).toBeDefined()\n",
        ),
        // Calling a generator function runs none of its body.
        (
            "export const run = (value: number) =>\n  function* () {\n    yield inner(value)\n  }\n",
            "  expect(run(2)()).toBeDefined()\n",
        ),
        // The test calls another export.
        (
            "export const run = (value: number) => value\nexport const other = (value: number) => () => inner(value)\n",
            "  expect(run(2)).toBe(2)\n",
        ),
    ];
    for from in ["run", "index"] {
        for (callers, body) in rows {
            let (class, missing) = change_with(from, callers, body)?;
            assert_eq!(
                class,
                ExposureClass::NoStaticPath,
                "{from}: {callers}{body}{missing}"
            );
        }
    }
    Ok(())
}
