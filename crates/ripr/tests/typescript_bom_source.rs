//! #18315: a UTF-8 byte-order mark on a TypeScript source file is encoding
//! metadata, not source. The diff parser drops it from line-1 changed text,
//! but the TypeScript workspace reader kept it, so text witnesses saw
//! `\u{feff}` before the first token: a named-constant boundary test read
//! `weakly_exposed` instead of `exposed`. Each case runs the same change
//! with and without a BOM on every TypeScript file (owner and test) and
//! requires the same findings.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const BOM: &str = "\u{feff}";

const OWNER_OLD: &str = "export const DISCOUNT_THRESHOLD = 100;\n\nexport function applyDiscount(total: number): number {\n    if (total > DISCOUNT_THRESHOLD) {\n        return 0.9;\n    }\n    return 1;\n}\n";
const OWNER_NEW: &str = "export const DISCOUNT_THRESHOLD = 100;\n\nexport function applyDiscount(total: number): number {\n    if (total >= DISCOUNT_THRESHOLD) {\n        return 0.9;\n    }\n    return 1;\n}\n";
/// Passes the boundary constant back: genuinely discriminating.
const TEST_BOUNDARY: &str = "import { applyDiscount, DISCOUNT_THRESHOLD } from '../src/pricing';\n\ntest('threshold constant imported from the owner module', () => {\n    expect(applyDiscount(DISCOUNT_THRESHOLD)).toBe(0.9);\n});\n";
/// Never reaches the boundary: must not read `exposed`, with or without a BOM.
const TEST_OFF_BOUNDARY: &str = "import { applyDiscount } from '../src/pricing';\n\ntest('far above the threshold', () => {\n    expect(applyDiscount(500)).toBe(0.9);\n});\n";

/// The false-`exposed` direction (#18315 comment): a loop-registered rounding
/// test whose rows are whole cents cannot tell `round` from `floor`. A BOM on
/// the test file made the rounding-mode guard skip its loop-row read and
/// credit the change as `exposed`.
const ROUNDING_OLD: &str =
    "export function toCents(amount: number): number {\n  return Math.round(amount * 100);\n}\n";
const ROUNDING_NEW: &str =
    "export function toCents(amount: number): number {\n  return Math.floor(amount * 100);\n}\n";
const ROUNDING_TEST: &str = "import { expect, test } from \"@playwright/test\";\nimport { toCents } from \"../src/rounding\";\n\nconst rows: Array<[number, number]> = [\n  [1, 100],\n  [2.5, 250],\n];\n\nfor (const [amount, cents] of rows) {\n  test(`converts ${amount}`, () => {\n    expect(toCents(amount)).toBe(cents);\n  });\n}\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    fn create(test: &str, bom: &str) -> Result<Self, String> {
        Self::create_files(
            ("src/pricing.ts", OWNER_OLD, OWNER_NEW),
            ("tests/pricing.test.ts", test),
            bom,
        )
    }

    fn create_files(
        owner: (&str, &str, &str),
        test: (&str, &str),
        bom: &str,
    ) -> Result<Self, String> {
        let (owner_path, owner_old, owner_new) = owner;
        let (test_path, test_text) = test;
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-typescript-bom-source-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "node_modules/\ntarget/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
        repo.write(owner_path, &format!("{bom}{owner_old}"))?;
        repo.write(test_path, &format!("{bom}{test_text}"))?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write(owner_path, &format!("{bom}{owner_new}"))?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    /// `(canonical_gap_id, classification)` of every finding, sorted.
    fn findings(&self) -> Result<Vec<(String, String)>, String> {
        let output: Output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"])
            .output()
            .map_err(|error| error.to_string())?;
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "check json must carry findings".to_string())?;
        let mut rows = findings
            .iter()
            .map(|finding| {
                let field = |name: &str| {
                    finding
                        .get(name)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| format!("finding must carry {name}: {finding}"))
                };
                Ok((field("canonical_gap_id")?, field("classification")?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        rows.sort();
        Ok(rows)
    }
}

/// Run the change without and with a BOM on owner and test; both must report
/// exactly the same findings, with the one predicate finding reading `expected`.
fn assert_bom_parity(test: &str, expected: &str) -> Result<(), String> {
    let plain = Repo::create(test, "")?.findings()?;
    let with_bom = Repo::create(test, BOM)?.findings()?;
    if plain.len() != 1 || plain[0].1 != expected {
        return Err(format!(
            "premise: exactly one finding reading {expected} without a BOM: {plain:?}"
        ));
    }
    if with_bom != plain {
        return Err(format!(
            "a BOM must not change the findings\nwithout: {plain:?}\nwith:    {with_bom:?}"
        ));
    }
    Ok(())
}

#[test]
fn bom_on_owner_and_test_keeps_the_boundary_constant_exposed() -> Result<(), String> {
    assert_bom_parity(TEST_BOUNDARY, "exposed")
}

#[test]
fn bom_on_owner_and_test_does_not_promote_an_off_boundary_test() -> Result<(), String> {
    let plain = Repo::create(TEST_OFF_BOUNDARY, "")?.findings()?;
    let with_bom = Repo::create(TEST_OFF_BOUNDARY, BOM)?.findings()?;
    if with_bom != plain {
        return Err(format!(
            "a BOM must not change the findings\nwithout: {plain:?}\nwith:    {with_bom:?}"
        ));
    }
    if plain.iter().any(|(_, class)| class == "exposed") {
        return Err(format!(
            "off-boundary test must not read exposed: {plain:?}"
        ));
    }
    Ok(())
}

#[test]
fn bom_on_owner_and_test_does_not_promote_a_loop_registered_rounding_test() -> Result<(), String> {
    let files = |bom| {
        Repo::create_files(
            ("src/rounding.ts", ROUNDING_OLD, ROUNDING_NEW),
            ("test/rounding.spec.ts", ROUNDING_TEST),
            bom,
        )
    };
    let plain = files("")?.findings()?;
    let with_bom = files(BOM)?.findings()?;
    if plain.is_empty() || plain.iter().any(|(_, class)| class == "exposed") {
        return Err(format!(
            "premise: whole-cent rows cannot tell round from floor, so no exposed finding without a BOM: {plain:?}"
        ));
    }
    if with_bom != plain {
        return Err(format!(
            "a BOM must not change the findings (false exposed)\nwithout: {plain:?}\nwith:    {with_bom:?}"
        ));
    }
    Ok(())
}
