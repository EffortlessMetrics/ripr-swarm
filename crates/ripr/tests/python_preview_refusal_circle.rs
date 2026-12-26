//! A Python preview finding whose repair packet is not ready (#17046).
//!
//! `ripr check` and `ripr agent repair` must not each point at an identifier
//! or route the other never prints. Covers both a static-limited Python
//! finding (`metaprogramming`) and a non-static-limited Python finding with
//! no repair card (`weakly_exposed`, no canonical gap). Every step runs the
//! real binary.

#![cfg(feature = "lang-python")]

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

fn repo(
    src_path: &str,
    src_before: &str,
    src_after: &str,
    test_path: &str,
    test_contents: &str,
) -> Result<Repo, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-refusal-circle-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let repo = Repo(root);
    let root = &repo.0;
    git(root, &["init", "-q"])?;
    write(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write(root, src_path, src_before)?;
    write(root, test_path, test_contents)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    write(root, src_path, src_after)?;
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

fn start_here_has_safe_next_action_for(check: &str, file_line: &str) -> bool {
    let mut lines = check.lines();
    if !lines.any(|line| line == "Start here:") {
        return false;
    }
    let block: Vec<&str> = lines.take_while(|line| line.starts_with("  ")).collect();
    let has_target = block.iter().any(|line| {
        *line == format!("  File: {file_line}") || *line == format!("  File: ./{file_line}")
    });
    let has_safe_action = block.iter().any(|line| {
        line.strip_prefix("  Safe next action: ")
            .is_some_and(|action| !action.trim().is_empty())
    });
    has_target && has_safe_action
}

#[test]
fn missing_safe_next_action_or_wrong_file_does_not_satisfy_the_target() {
    let missing_action = "Start here:\n  File: src/models.py:2\n  Language: python\n";
    assert!(!start_here_has_safe_next_action_for(
        missing_action,
        "src/models.py:2"
    ));
    let wrong_file = "Start here:\n  Safe next action: check by hand\n  File: src/other.py:1\n";
    assert!(!start_here_has_safe_next_action_for(
        wrong_file,
        "src/models.py:2"
    ));
}

fn assert_python_refusal_agreement(
    repo: &Repo,
    file_line: &str,
    probe_prefix: &str,
    expected_reason_fragment: &str,
) -> Result<(), String> {
    let root = &repo.0;
    let (_, check) = ripr(root, &["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Language: python") && check.contains("no repair start offered"),
        "precondition: check offers no repair start:\n{check}"
    );
    assert!(
        !check.contains("has no gap ID"),
        "check must not claim a Python finding has no gap ID when it carries a probe id:\n{check}"
    );
    assert!(
        check.contains("ripr has no complete repair packet for this Python finding")
            && check.contains(expected_reason_fragment),
        "check must name the Python packet state ({expected_reason_fragment}):\n{check}"
    );
    assert!(
        check.contains("follow the Safe next action above")
            && !check.contains("as the Next step above says"),
        "check must point at Safe next action (what Python prints), not Next step:\n{check}"
    );
    assert!(
        start_here_has_safe_next_action_for(&check, file_line),
        "check must display a Safe next action for {file_line}:\n{check}"
    );

    let (_, agent) = ripr(root, &["check", "--format", "agent", "--base", "HEAD~1"])?;
    let probe_id = agent
        .split_whitespace()
        .find(|word| word.starts_with(probe_prefix))
        .ok_or_else(|| format!("no probe id ({probe_prefix}) in agent output:\n{agent}"))?
        .to_string();
    assert!(
        check.contains(&probe_id),
        "human check output must carry the same probe id ({probe_id}):\n{check}"
    );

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
            && refusal.contains("follow the manual route it prints")
            && !refusal.contains("has no agent repair start")
            && !refusal.contains("as `ripr check` prints it"),
        "the probe-id refusal must agree with check's output:\n{refusal}"
    );
    Ok(())
}

#[test]
fn python_static_limit_check_and_agent_repair_agree() -> Result<(), String> {
    let repo = repo(
        "src/models.py",
        "def build_model(name):\n    return type(name, (), {})\n",
        "def build_model(name):\n    return type(name, (), {\"kind\": \"preview\"})\n",
        "tests/test_models.py",
        "from src.models import build_model\n\n\ndef test_build_model_sets_name():\n    assert build_model(\"Invoice\").__name__ == \"Invoice\"\n",
    )?;
    assert_python_refusal_agreement(
        &repo,
        "src/models.py:2",
        "probe:src_models.py:python_preview:",
        "analysis limit: code generated at run time",
    )
}

const PYTHON_NO_CARD_GENERIC_REASON: &str =
    "static evidence names the missing check but not enough to build a card from it";

fn gap_id_from_check(check: &str) -> Result<String, String> {
    check
        .lines()
        .find_map(|line| line.strip_prefix("  Gap ID (for scripts): "))
        .map(str::to_string)
        .ok_or_else(|| format!("check printed no gap id:\n{check}"))
}

#[test]
fn python_generic_no_card_gap_id_refusal_carries_the_shared_explanation() -> Result<(), String> {
    // #19903: the adversarial buffer-token fixture prints a Missing check and
    // a canonical gap id; agent repair must name the same generic decline the
    // ledger uses, not only the bare bounded-route sentence.
    let repo = repo(
        "src/pack.py",
        "def pack(items, limit):\n    buffer = list(items)\n    if len(buffer) < limit:\n        return buffer\n    return buffer[:limit]\n",
        "def pack(items, limit):\n    buffer = list(items)\n    if len(buffer) <= limit:\n        return buffer\n    return buffer[:limit]\n",
        "tests/test_pack.py",
        "from src.pack import pack\n\n\ndef test_pack_returns_list():\n    buffered_output = list(pack([1, 2], 5)[:2])\n    assert buffered_output == [1, 2]\n",
    )?;
    let root = &repo.0;
    let (_, check) = ripr(root, &["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Missing check:"),
        "precondition: check prints a Missing check:\n{check}"
    );
    let gap_id = gap_id_from_check(&check)?;
    assert!(
        gap_id.starts_with("gap:python:src/pack.py:pack:"),
        "unexpected gap id `{gap_id}`:\n{check}"
    );
    let (status, refusal) = ripr(
        root,
        &[
            "agent", "repair", "--gap-id", &gap_id, "--base", "HEAD~1", "--phase", "before",
        ],
    )?;
    assert_eq!(status, Some(3), "{refusal}");
    assert!(
        refusal.contains(PYTHON_NO_CARD_GENERIC_REASON)
            && refusal.contains("no repair attempt was started")
            && refusal.contains("ripr has no bounded repair route and verify command for this gap"),
        "the gap-id refusal must carry the shared generic explanation:\n{refusal}"
    );
    if root.join("target/ripr/workflow").exists() {
        return Err(format!(
            "the refused start left workflow artifacts behind:\n{refusal}"
        ));
    }
    Ok(())
}

#[test]
fn python_no_card_finding_check_and_agent_repair_agree() -> Result<(), String> {
    let repo = repo(
        "src/lib.py",
        "import warnings\n\n\ndef headers(env):\n    warnings.warn(\n        \"headers() is deprecated\",\n        DeprecationWarning,\n        stacklevel=2,\n    )\n    return {\"a\": env}\n",
        "import warnings\n\n\ndef headers(env):\n    warnings.warn(\n        \"headers() is deprecated\",\n        DeprecationWarning,\n        stacklevel=3,\n    )\n    return {\"a\": env}\n",
        "tests/test_lib.py",
        "from src.lib import headers\n\n\ndef test_headers():\n    assert headers(\"x\") == {\"a\": \"x\"}\n",
    )?;
    assert_python_refusal_agreement(
        &repo,
        "src/lib.py:8",
        "probe:src_lib.py:python_preview:",
        "static evidence names the missing check but not enough to build a card from it",
    )
}
