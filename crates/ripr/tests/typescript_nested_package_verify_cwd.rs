//! #18019: a nested TypeScript package's verify command runs from its package
//! directory, and every surface carries that one decision (the package root
//! the producer already resolves, #5439), the way a nested Python project does
//! (`verify_cwd`, #15302).
//!
//! Run from the repository root, `npx --no-install vitest run test/price.test.ts`
//! cannot find `test/price.test.ts` (it lives under `web/packages/a`). The raw
//! command stays package-relative next to `cwd`/`verify_cwd`; human text prints
//! the rooted `(cd -- <dir> && ...)` form. A root-level package is the control:
//! no cwd, the plain command, unchanged. Windows carries the same directory
//! (#20838), so this file runs there as well.

#![cfg(feature = "lang-typescript")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const PRICE_BASE: &str = "export function discountRate(tier: string): number {\n  return tier === \"pro\" ? 0.1 : 0;\n}\n";
const PRICE_HEAD: &str = "export function discountRate(tier: string): number {\n  return tier === \"pro\" ? 0.2 : 0;\n}\n";
const TEST: &str = "import { it, expect } from \"vitest\";\nimport { discountRate } from \"../src/price\";\n\nit(\"pro discount\", () => {\n  expect(discountRate(\"pro\")).toBeGreaterThan(0);\n});\n";
const PACKAGE: &str = "{\"name\":\"pkg\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}";
const CONFIG: &str = "[languages]\nenabled = [\"rust\", \"typescript\"]\n";
const RAW: &str = "npx --no-install vitest run test/price.test.ts";

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A git repository with a base commit and a head commit that moves the
/// `pro` rate of `<package>/src/price.ts`. `package` is `""` for a root-level
/// package or a nested directory such as `web/packages/a`.
fn materialize(package: &str) -> Result<(TempDirGuard, PathBuf), String> {
    materialize_with(package, PACKAGE)
}

fn materialize_with(package: &str, package_json: &str) -> Result<(TempDirGuard, PathBuf), String> {
    let launch = std::env::temp_dir().join(format!(
        "ripr-ts-nested-verify-cwd-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(launch.clone());
    let root = launch.join("repo");
    let at = |file: &str| {
        if package.is_empty() {
            file.to_string()
        } else {
            format!("{package}/{file}")
        }
    };
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    write(&root, "ripr.toml", CONFIG)?;
    write(&root, "README.md", "monorepo\n")?;
    write(&root, &at("package.json"), package_json)?;
    write(&root, &at("package-lock.json"), "{}")?;
    write(&root, &at("src/price.ts"), PRICE_BASE)?;
    write(&root, &at("test/price.test.ts"), TEST)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, &at("src/price.ts"), PRICE_HEAD)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// Run `ripr <args>` literally from the repository root.
fn ripr(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr {args:?} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn check(root: &Path, format: &str) -> Result<String, String> {
    ripr(
        root,
        &["check", "--quiet", "--base", "HEAD~1", "--format", format],
    )
}

fn finding(json: &str) -> Result<serde_json::Value, String> {
    let document: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("check JSON: {error}"))?;
    document["findings"]
        .as_array()
        .and_then(|findings| {
            findings
                .iter()
                .find(|finding| finding["language"] == "typescript")
        })
        .cloned()
        .ok_or_else(|| format!("no typescript finding:\n{json}"))
}

#[test]
fn nested_package_verify_runs_from_the_package_directory_on_every_surface() -> Result<(), String> {
    let (_guard, root) = materialize("web/packages/a")?;
    let rooted = format!("(cd -- web/packages/a && {RAW})");

    let json = check(&root, "json")?;
    let finding = finding(&json)?;
    let card = &finding["typescript_preview_card"]["verify"];
    assert_eq!(card["command"], RAW, "{json}");
    assert_eq!(card["cwd"], "web/packages/a", "{json}");
    let packet = &finding["typescript_repair_packet"];
    assert_eq!(packet["verify_command"], RAW, "{json}");
    assert_eq!(packet["verify_cwd"], "web/packages/a", "{json}");

    let full = check(&root, "human-full")?;
    let verify_lines: Vec<&str> = full
        .lines()
        .filter(|line| line.trim_start().starts_with("verify:"))
        .collect();
    assert_eq!(
        verify_lines,
        vec![format!("  verify: {rooted}"); 2],
        "preview card and repair packet verify lines:\n{full}"
    );

    let human = check(&root, "human")?;
    assert!(
        human.contains(&format!("run `{rooted}`")),
        "safe next action:\n{human}"
    );
    assert!(
        !human.contains(&format!("run `{RAW}`")),
        "unrooted command in:\n{human}"
    );

    // The gap ledger keeps the raw command next to the same directory, which
    // is how agent packets and review comments root it.
    let check_output = root.join("check-output.json");
    std::fs::write(&check_output, &json).map_err(|error| format!("write check JSON: {error}"))?;
    let ledger_path = root.join("ledger.json");
    ripr(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--check-output",
            "check-output.json",
            "--root",
            ".",
            "--out",
            "ledger.json",
        ],
    )?;
    let ledger: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&ledger_path).map_err(|error| format!("read ledger: {error}"))?,
    )
    .map_err(|error| format!("ledger JSON: {error}"))?;
    let record = ledger["records"]
        .as_array()
        .and_then(|records| {
            records
                .iter()
                .find(|record| record["language"] == "typescript")
        })
        .ok_or_else(|| format!("no typescript ledger record:\n{ledger}"))?;
    assert_eq!(record["verification_commands"][0], RAW, "{record}");
    assert_eq!(record["verify_cwd"], "web/packages/a", "{record}");
    assert_eq!(record["typescript_package_root"], "web/packages/a");

    Ok(())
}

#[test]
fn root_level_package_verify_stays_unrooted() -> Result<(), String> {
    let (_guard, root) = materialize("")?;

    let json = check(&root, "json")?;
    let finding = finding(&json)?;
    let card = &finding["typescript_preview_card"]["verify"];
    assert_eq!(card["command"], RAW, "{json}");
    assert!(card.get("cwd").is_none(), "{json}");
    assert_eq!(finding["typescript_repair_packet"]["verify_command"], RAW);
    assert!(
        finding["typescript_repair_packet"]
            .get("verify_cwd")
            .is_none(),
        "{json}"
    );
    assert!(!json.contains("verify_cwd"), "{json}");

    let full = check(&root, "human-full")?;
    let verify_lines: Vec<&str> = full
        .lines()
        .filter(|line| line.trim_start().starts_with("verify:"))
        .collect();
    assert_eq!(verify_lines, vec![format!("  verify: {RAW}"); 2], "{full}");
    assert!(!full.contains("cd --"), "{full}");
    let human = check(&root, "human")?;
    assert!(human.contains(&format!("run `{RAW}`")), "{human}");
    assert!(!human.contains("cd --"), "{human}");
    Ok(())
}

#[test]
fn selected_root_below_the_repository_roots_the_cwd_at_that_root() -> Result<(), String> {
    let (_guard, root) = materialize("web/packages/a")?;
    let json = ripr(
        &root,
        &[
            "check", "--quiet", "--root", "web", "--base", "HEAD~1", "--format", "json",
        ],
    )?;
    let finding = finding(&json)?;
    // Relative to the selected root `web`, not to the repository root.
    assert_eq!(
        finding["typescript_preview_card"]["verify"]["cwd"], "packages/a",
        "{json}"
    );
    assert_eq!(
        finding["typescript_repair_packet"]["verify_cwd"], "packages/a",
        "{json}"
    );
    assert_eq!(
        finding["typescript_preview_card"]["verify"]["command"], RAW,
        "{json}"
    );
    assert!(!json.contains("web/packages"), "{json}");
    Ok(())
}

/// #20823: human text prints a command to paste where `ripr` ran. Inside the
/// package the raw command already runs there, and from another directory the
/// `cd` starts from that directory. JSON keeps its root-relative `cwd`.
#[test]
fn human_verify_command_runs_from_the_directory_ripr_ran_in() -> Result<(), String> {
    let (_guard, root) = materialize("web/packages/a")?;
    std::fs::create_dir_all(root.join("web/docs")).map_err(|error| format!("mkdir: {error}"))?;
    for (from, shown) in [
        ("web/packages/a", RAW.to_string()),
        ("web/packages/a/src", format!("(cd -- .. && {RAW})")),
        ("web/docs", format!("(cd -- ../packages/a && {RAW})")),
    ] {
        let full = check(&root.join(from), "human-full")?;
        let verify_lines: Vec<&str> = full
            .lines()
            .filter(|line| line.trim_start().starts_with("verify:"))
            .collect();
        assert_eq!(
            verify_lines,
            vec![format!("  verify: {shown}"); 2],
            "from {from}:\n{full}"
        );
        let human = check(&root.join(from), "human")?;
        assert!(
            human.contains(&format!("run `{shown}`")),
            "{from}:\n{human}"
        );
        let json = check(&root.join(from), "json")?;
        let packet = &finding(&json)?["typescript_repair_packet"];
        assert_eq!(packet["verify_cwd"], "web/packages/a", "{from}: {json}");
        assert_eq!(packet["verify_command"], RAW, "{from}: {json}");
    }

    // A root-level package run from a subdirectory needs the way back up.
    let (_guard, root) = materialize("")?;
    let full = check(&root.join("src"), "human-full")?;
    assert!(
        full.contains(&format!("  verify: (cd -- .. && {RAW})")),
        "{full}"
    );
    Ok(())
}

#[test]
fn review_comments_root_the_command_once_and_never_double_wrap() -> Result<(), String> {
    let (_guard, root) = materialize("web/packages/a")?;
    let out = root.join("comments.json");
    let json = check(&root, "json")?;
    std::fs::write(root.join("check-output.json"), &json)
        .map_err(|error| format!("write check JSON: {error}"))?;
    ripr(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--check-output",
            "check-output.json",
            "--root",
            ".",
            "--out",
            "ledger.json",
        ],
    )?;
    ripr(
        &root,
        &[
            "review-comments",
            "--root",
            ".",
            "--gap-ledger",
            "ledger.json",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--out",
            "comments.json",
        ],
    )?;
    let text =
        std::fs::read_to_string(&out).map_err(|error| format!("read review comments: {error}"))?;
    assert!(
        text.contains(&format!("(cd -- ./web/packages/a && {RAW})")),
        "rooted verify in review comments:\n{text}"
    );
    assert!(!text.contains("cd -- web/packages/a && (cd"), "{text}");
    assert_eq!(
        text.matches("cd --").count(),
        text.matches("(cd --").count()
    );
    assert!(!text.contains("(cd -- ./web/packages/a && (cd"), "{text}");
    Ok(())
}

#[test]
fn nested_package_without_a_verify_command_carries_no_cwd() -> Result<(), String> {
    // No test runner is declared, so no verify command is evidence-backed;
    // the package directory alone must not invent a cwd.
    let (_guard, root) = materialize_with("web/packages/a", "{\"name\":\"pkg\"}")?;
    let json = check(&root, "json")?;
    let finding = finding(&json)?;
    // The card and the nested package root must exist, or the absence
    // checks below would pass on a missing card.
    assert!(finding["typescript_preview_card"].is_object(), "{json}");
    assert!(
        finding["typescript_preview_card"]["verify"].is_object(),
        "{json}"
    );
    assert!(
        finding["evidence"].as_array().is_some_and(|lines| lines
            .iter()
            .any(|line| line == "typescript_package_root: web/packages/a")),
        "{json}"
    );
    assert!(
        finding["typescript_preview_card"]["verify"]["command"].is_null(),
        "{json}"
    );
    assert!(!json.contains("verify_cwd"), "{json}");
    assert!(
        finding["typescript_preview_card"]["verify"]
            .get("cwd")
            .is_none(),
        "{json}"
    );
    Ok(())
}

/// #20823: `@types/node` is typings. A package that lists nothing else, in a
/// workspace whose root owns Vitest, runs `node --test` only on a file that
/// names `node:test`; a Vitest file there fails at startup under it.
#[test]
fn node_typings_print_node_test_only_for_a_file_that_names_it() -> Result<(), String> {
    let (_guard, root) = materialize_with(
        "packages/a",
        "{\"name\":\"a\",\"devDependencies\":{\"@types/node\":\"^22.0.0\"}}",
    )?;
    write(
        &root,
        "package.json",
        "{\"name\":\"root\",\"private\":true,\"workspaces\":[\"packages/*\"],\"devDependencies\":{\"vitest\":\"^3.0.0\"}}",
    )?;
    for vitest_file in [TEST, &TEST[TEST.find('\n').map_or(0, |at| at + 1)..]] {
        write(&root, "packages/a/test/price.test.ts", vitest_file)?;
        for format in ["json", "human", "human-full"] {
            let output = check(&root, format)?;
            assert!(output.contains("price.test.ts"), "{output}");
            assert!(!output.contains("node --test"), "{output}");
            assert!(!output.contains("node_test"), "{output}");
        }
    }

    write(
        &root,
        "packages/a/test/price.test.ts",
        "import { it } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { discountRate } from \"../src/price\";\n\nit(\"pro discount\", () => {\n  assert.ok(discountRate(\"pro\") > 0);\n});\n",
    )?;
    let output = check(&root, "json")?;
    assert!(
        output.contains("node --test test/price.test.ts"),
        "{output}"
    );
    Ok(())
}
