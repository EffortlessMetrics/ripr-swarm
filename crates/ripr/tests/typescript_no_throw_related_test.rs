//! RIPR-SPEC-0224: a check that nothing is thrown is not where a changed
//! error is checked, and its `.not` is shown.
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, RelatedTest, RelatedTestMiss};
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

const THROW: (&str, &str) = (
    "  if (a < 0) {\n    throw new Error('bad');\n  }\n  return a;\n",
    "@@ -3 +3 @@\n-    throw new Error('wrong');\n+    throw new Error('bad');\n",
);
/// The `ms` package spelling: the message is on its own line.
const MESSAGE_LINE: (&str, &str) = (
    "  if (a < 0) {\n    throw new Error(\n      `bad ${a}`,\n    );\n  }\n  return a;\n",
    "@@ -4 +4 @@\n-      `wrong ${a}`,\n+      `bad ${a}`,\n",
);
/// The edit adds the throw, so a check that nothing is thrown can notice it.
const ADDED_THROW: (&str, &str) = (
    "  if (a < 0) {\n    throw new Error('bad');\n  }\n  return a;\n",
    "@@ -3 +3 @@\n-    return 0;\n+    throw new Error('bad');\n",
);
const VITEST: &str = "import { expect, it } from 'vitest';";
const NODE: &str = "import assert from 'node:assert/strict';\nimport { it } from 'node:test';";

fn check(change: (&str, &str), imports: &str, tests: &str) -> Result<Finding, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("src/f.ts"),
        format!("export function f(a: number): number {{\n{}}}\n", change.0),
    )?;
    fs::write(
        root.join("test/f.test.ts"),
        format!("{imports}\nimport {{ f }} from '../src/f';\n{tests}\n"),
    )?;
    fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n{}",
            change.1
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(root.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    assert_eq!(report.findings.len(), 1, "{tests}");
    report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| "missing finding".into())
}

fn fix_site(finding: &Finding) -> Result<(String, Option<String>), Box<dyn Error>> {
    let site = ripr::domain::DiagnosticWitness::from_finding(finding)
        .and_then(|witness| witness.fix_site)
        .ok_or("no fix site")?;
    Ok((site.test_name, site.current_oracle))
}

fn row<'a>(finding: &'a Finding, name: &str) -> Result<&'a RelatedTest, Box<dyn Error>> {
    finding
        .related_tests
        .iter()
        .find(|test| test.name == name)
        .ok_or_else(|| format!("no row `{name}`").into())
}

#[test]
fn a_changed_error_names_the_test_that_sees_it() -> Result<(), Box<dyn Error>> {
    let vitest = "it('accepts', () => { expect(() => { f(1); }).not.toThrow(); });\n\
                  it('refuses', () => { expect(() => { f(-1); }).toThrow(); });";
    let node = "it('accepts', () => { assert.doesNotThrow(() => { f(1); }); });\n\
                it('refuses', () => { assert.throws(() => { f(-1); }); });";
    for (change, imports, tests) in [
        (THROW, VITEST, vitest),
        (MESSAGE_LINE, VITEST, vitest),
        (THROW, NODE, node),
    ] {
        let finding = check(change, imports, tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(fix_site(&finding)?.0, "refuses", "{change:?} {tests}");
        assert_eq!(
            row(&finding, "accepts")?.miss,
            Some(RelatedTestMiss::AssertionNotObserving),
            "{change:?} {tests}"
        );
        assert_eq!(
            row(&finding, "refuses")?.miss,
            Some(RelatedTestMiss::WeakAssertion),
            "{change:?} {tests}"
        );
    }
    Ok(())
}

#[test]
fn a_negated_check_keeps_its_not_in_the_text() -> Result<(), Box<dyn Error>> {
    let finding = check(
        THROW,
        VITEST,
        "it('accepts', () => { expect(() => { f(1); }).not.toThrow(); });",
    )?;
    assert_eq!(
        fix_site(&finding)?.1.as_deref(),
        Some("expect(...).not.toThrow()")
    );
    Ok(())
}

#[test]
fn one_test_with_both_checks_shows_the_one_that_sees_the_error() -> Result<(), Box<dyn Error>> {
    let finding = check(
        THROW,
        VITEST,
        "it('both', () => { expect(() => { f(-1); }).toThrow(); expect(() => { f(1); }).not.toThrow(); });",
    )?;
    let both = row(&finding, "both")?;
    assert_eq!(both.oracle.as_deref(), Some("expect(...).toThrow()"));
    assert_eq!(both.miss, Some(RelatedTestMiss::WeakAssertion));
    Ok(())
}

#[test]
fn a_no_throw_check_still_counts_when_it_can_notice() -> Result<(), Box<dyn Error>> {
    let added = check(
        ADDED_THROW,
        VITEST,
        "it('accepts', () => { expect(() => { f(-1); }).not.toThrow(); });",
    )?;
    assert_eq!(
        row(&added, "accepts")?.miss,
        Some(RelatedTestMiss::WeakAssertion)
    );
    // `.not.toThrow('wrong')` fails on the old message, so it reads the error.
    let named = check(
        THROW,
        VITEST,
        "it('accepts', () => { expect(() => { f(-1); }).not.toThrow('wrong'); });",
    )?;
    let named = row(&named, "accepts")?;
    assert_eq!(named.miss, Some(RelatedTestMiss::WeakAssertion));
    assert_eq!(
        named.oracle.as_deref(),
        Some("expect(...).not.toThrow(...)")
    );
    Ok(())
}

/// A `catch` that compares the message lets the new error through, so the
/// check does see the edit, whoever catches: the owner or its caller.
#[test]
fn a_no_throw_check_still_counts_when_the_error_is_caught() -> Result<(), Box<dyn Error>> {
    const CAUGHT: (&str, &str) = (
        "  try {\n    if (a < 0) {\n      throw new Error('worse');\n    }\n  } catch (e) {\n    if ((e as Error).message !== 'bad') throw e;\n  }\n  return a;\n",
        "@@ -4 +4 @@\n-      throw new Error('bad');\n+      throw new Error('worse');\n",
    );
    let guarded = "function guarded(a: number) {\n  try { return f(a); } catch (e) { if ((e as Error).message !== 'bad') throw e; }\n}\n";
    for (change, helper, call) in [(CAUGHT, "", "f"), (THROW, guarded, "guarded")] {
        let finding = check(
            change,
            VITEST,
            &format!(
                "{helper}it('accepts', () => {{ expect(() => {{ {call}(-1); }}).not.toThrow(); f(1); }});"
            ),
        )?;
        assert_eq!(
            row(&finding, "accepts")?.miss,
            Some(RelatedTestMiss::WeakAssertion),
            "{call}"
        );
    }
    Ok(())
}
