//! A TypeScript preview finding whose repair packet is not ready (#16326).
//!
//! `ripr check` and `ripr agent repair` must not each point at an identifier
//! or route the other never prints. The finding is `weakly_exposed` under an
//! exact assertion on a changed default parameter whose old/new defaults agree
//! on the omitting call, so value-aware promotion stays off while the adapter
//! still cannot turn the finding into a repair packet. Every step runs the
//! real binary.

#![cfg(feature = "lang-typescript")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn write(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn repo() -> Result<Repo, String> {
    repo_in("ts")
}

/// The same project with `ext` source files: `ts` is typed, `js` is the
/// untyped JavaScript the shared adapter also analyzes.
fn repo_in(ext: &str) -> Result<Repo, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-refusal-circle-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let repo = Repo(root);
    let root = &repo.0;
    git(root, &["init", "-q"])?;
    write(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write(
        root,
        "package.json",
        "{\"name\":\"r\",\"devDependencies\":{\"vitest\":\"^1.0.0\"}}\n",
    )?;
    let source = |default: u8| match ext {
        "js" => format!("export function f(x, n = {default}) {{\n  return x * n;\n}}\n"),
        _ => format!(
            "export function f(x: number, n: number = {default}): number {{\n  return x * n;\n}}\n"
        ),
    };
    write(root, &format!("src/f.{ext}"), &source(3))?;
    write(
        root,
        &format!("src/f.test.{ext}"),
        "import { test, expect } from 'vitest';
import { f } from './f';
test('pins', () => { expect(f(0)).toBe(0); });
",
    )?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    write(root, &format!("src/f.{ext}"), &source(4))?;
    git(root, &["commit", "-q", "-am", "change"])?;
    Ok(repo)
}

fn ripr(root: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("ripr {args:?}: {error}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok((output.status.code(), text))
}

fn target_has_next_step(check: &str) -> bool {
    let mut lines = check.lines();
    if !lines.any(|line| matches!(line, "  File: src/f.ts:1" | "  File: ./src/f.ts:1")) {
        return false;
    }
    lines
        .take_while(|line| line.starts_with("  ") && !line.starts_with("  File: "))
        .any(|line| {
            line.strip_prefix("  Next step: ")
                .or_else(|| line.strip_prefix("  Next step — "))
                .is_some_and(|step| !step.trim().is_empty())
        })
}

#[test]
fn another_findings_next_step_does_not_satisfy_the_target() {
    let check = "  File: src/f.ts:1\n  Language: typescript\n  File: src/f.ts:2\n  Next step: exercise the second change\n";
    assert!(!target_has_next_step(check));
}

#[test]
fn check_and_agent_repair_stop_pointing_at_output_the_other_never_prints() -> Result<(), String> {
    let repo = repo()?;
    let root = &repo.0;
    let (_, check) = ripr(root, &["check", "--base", "HEAD~1"])?;
    // Precondition: the finding is a TypeScript preview one with no ready packet.
    assert!(
        check.contains("Language: typescript") && check.contains("no repair start offered"),
        "precondition: check offers no repair start:\n{check}"
    );
    assert!(
        !check.contains("has no gap ID"),
        "check must not claim a finding has no gap ID when it carries one:\n{check}"
    );
    assert!(
        check.contains("repair packet"),
        "check names the packet state instead:\n{check}"
    );
    // The refusals send the reader to this finding's Next step, so check
    // must print one on the target row, not only on another finding.
    assert!(
        target_has_next_step(&check),
        "check must display a Next step for the finding at src/f.ts:1:\n{check}"
    );
    let (_, agent) = ripr(root, &["check", "--format", "agent", "--base", "HEAD~1"])?;
    let probe_id = agent
        .split_whitespace()
        .find(|word| word.starts_with("probe:src_f.ts:typescript_preview:"))
        .ok_or_else(|| format!("no probe id in agent output:\n{agent}"))?
        .to_string();

    let (status, refusal) = ripr(
        root,
        &[
            "agent", "repair", "--gap-id", &probe_id, "--phase", "before",
        ],
    )?;
    assert_eq!(status, Some(2), "{refusal}");
    assert!(
        refusal.contains("is a finding id, not a gap id")
            && refusal.contains("ripr explain")
            && !refusal.contains("has no agent repair start")
            && !refusal.contains("as `ripr check` prints it"),
        "the probe-id refusal names what it is and where the id belongs:\n{refusal}"
    );

    let gap_id = probe_id.replacen("probe:src_f.ts:", "gap:typescript:", 1);
    let (status, refusal) = ripr(
        root,
        &[
            "agent", "repair", "--gap-id", &gap_id, "--base", "HEAD~1", "--phase", "before",
        ],
    )?;
    // #19533: a known gap whose packet is not ready is a typed refusal.
    assert_eq!(status, Some(3), "{refusal}");
    assert!(
        refusal.contains("the repair packet is not ready")
            && refusal.contains("offers no repair start for this finding")
            && !refusal.contains("remain the manual route"),
        "the not-ready refusal points at no route check does not print:\n{refusal}"
    );
    Ok(())
}

/// #17731: the reason a repair start is withheld names the finding's own
/// language wherever the screen gives it. The `Safe next action` line gives
/// it, so the withheld-start line only points there. While the two lines
/// named different languages, a JavaScript finding printed both reasons.
#[test]
fn withheld_start_reason_names_the_findings_own_language() -> Result<(), String> {
    for (ext, own, other) in [
        ("js", "JavaScript", "TypeScript"),
        ("ts", "TypeScript", "JavaScript"),
    ] {
        let repo = repo_in(ext)?;
        let (_, check) = ripr(&repo.0, &["check", "--base", "HEAD~1"])?;
        assert!(
            check.contains(&format!(
                "this {own} preview finding's repair packet is not ready ({own} preview "
            )),
            "precondition: {ext} check gives the reason in the action line:\n{check}"
        );
        assert!(
            check.contains("no repair start offered: see the Safe next action above"),
            "{ext}: the withheld start points at that reason:\n{check}"
        );
        assert!(
            !check.contains(&format!("{other} preview")),
            "{ext}: no line names the other language:\n{check}"
        );
    }
    Ok(())
}
