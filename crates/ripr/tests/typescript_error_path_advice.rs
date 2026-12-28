//! The next step for a changed rejection asks for an error assertion
//! (#21337, RIPR-SPEC-0243).
//!
//! `toBe` / `toEqual` check a returned value. A changed `throw` or
//! `Promise.reject(..)` returns none, so that advice cannot be followed: the
//! zustand case of #21212 needs `rejects.toThrow(..)`.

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

const SOURCE: &str = "export function load(read: () => string): Promise<string> {\n  try {\n    return Promise.resolve(read())\n  } catch (error) {\n    return Promise.reject(error)\n  }\n}\n";

/// The class and next step of the changed `Promise.reject(error)` line when
/// the only test file is `imports` plus one test with `body`.
fn next_step(imports: &str, body: &str) -> Result<(ExposureClass, String), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-ts-error-path-advice-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    let test = format!(
        "{imports}\nimport {{ load }} from '../src/load'\n\ntest('load', async () => {{\n  {body}\n}})\n"
    );
    for (path, text) in [
        ("package.json", "{\"name\":\"w\"}\n"),
        ("src/load.ts", SOURCE),
        ("tests/load.test.ts", test.as_str()),
        (
            "diff.patch",
            "diff --git a/src/load.ts b/src/load.ts\nindex 1111111..2222222 100644\n--- a/src/load.ts\n+++ b/src/load.ts\n@@ -5,1 +5,1 @@\n-    return Promise.resolve('')\n+    return Promise.reject(error)\n",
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
            finding.recommended_next_step.clone().unwrap_or_default(),
        )),
        findings => Err(format!("expected one finding, got {}", findings.len())),
    }
}

const VITEST: &str = "import { expect, test } from 'vitest'";

#[test]
fn a_changed_rejection_with_no_error_assertion_asks_for_one() -> Result<(), String> {
    let (class, step) = next_step(VITEST, "expect(await load(() => 'a')).toBeTruthy()")?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    assert!(step.contains("asserts the exact error"), "{step}");
    assert!(step.contains("`rejects`"), "{step}");
    assert!(!step.contains("toEqual"), "{step}");
    Ok(())
}

#[test]
fn a_related_error_assertion_is_checked_before_another_test_is_asked_for() -> Result<(), String> {
    let boom = "() => { throw new Error('boom') }";
    for (imports, body, form) in [
        (
            VITEST,
            format!("await expect(load({boom})).rejects.toThrow()"),
            "toThrow('<message>')",
        ),
        (
            "import test from 'node:test'\nimport assert from 'node:assert'",
            format!("await assert.rejects(load({boom}))"),
            "assert.rejects",
        ),
    ] {
        let (class, step) = next_step(imports, &body)?;
        // The advice changes, the class does not.
        assert_eq!(class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            step.contains("check by hand whether that test already notices this change"),
            "{body}: {step}"
        );
        assert!(step.contains(form), "{body}: {step}");
        assert!(!step.contains("toEqual"), "{body}: {step}");
    }
    Ok(())
}
