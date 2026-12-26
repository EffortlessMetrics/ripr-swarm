//! Exercise the installed CLI from a protected control checkout. The source
//! argument names only a Git object store. No candidate binary is available.
use super::{Fixture, Output, test_support};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

type TestResult<T = ()> = Result<T, String>;

fn write(repo: &Fixture, name: &str, value: &str) -> TestResult {
    let path = repo.0.join(name);
    std::fs::create_dir_all(path.parent().ok_or("fixture parent")?).map_err(|e| e.to_string())?;
    std::fs::write(path, value).map_err(|e| e.to_string())
}

fn commit(repo: &Fixture, subject: &str) -> TestResult<String> {
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "--allow-empty", "-qm", subject])?;
    Ok(repo.git(&["rev-parse", "HEAD"])?.trim().to_owned())
}

fn fixture() -> TestResult<(Fixture, String)> {
    let repo = Fixture::from_paths(
        &test_support::workspace_root()?,
        test_support::scratch("qualification-plan")?,
        &[
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "tools/repo-policy",
            "xtask/src/policy/user_text.rs",
            ".cargo/config.toml",
            ".config/nextest.toml",
            ".github/workflows/routed-rust.yml",
            ".github/workflows/rust-gates.yml",
            ".github/workflows/rust-test-shards.yml",
            ".github/workflows/vscode-e2e.yml",
        ],
    )?;
    repo.git(&["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("commit.gpgSign", "false"),
        ("core.hooksPath", ".git/no-hooks"),
        ("user.name", "Plan fixture"),
        ("user.email", "fixture@example.invalid"),
    ] {
        repo.git(&["config", key, value])?;
    }
    write(&repo, "input.rs", "original\n")?;
    let base = commit(&repo, "protected main")?;
    Ok((repo, base))
}

struct Request<'a> {
    repo: &'a Fixture,
    protected: &'a str,
    base: &'a str,
    head: &'a str,
    constituents: Value,
}

fn member(pr: u64) -> Value {
    json!({"pr":pr,"head":format!("{pr:040x}"),"queue_entry":format!("QE_{pr}"),"docs_only":"true"})
}

impl Request<'_> {
    fn run(&self, action: &str, attempt: &str) -> TestResult<Output> {
        self.event(
            action,
            attempt,
            "merge_group",
            "candidate_current_unique_bounded",
        )
    }

    fn event(&self, action: &str, attempt: &str, event: &str, reason: &str) -> TestResult<Output> {
        self.repo
            .command("qualification-plan")?
            .env("GITHUB_EVENT_NAME", event)
            .env("GITHUB_REPOSITORY", "example/project")
            .env("GITHUB_RUN_ID", "7788")
            .env("GITHUB_RUN_ATTEMPT", attempt)
            .env("GITHUB_SHA", self.head)
            .args([
                "--source",
                ".git",
                "--protected-main",
                self.protected,
                "--event-base",
                self.base,
                "--head",
                self.head,
                "--constituents",
                &self.constituents.to_string(),
                "--labels",
                "",
                "--reason",
                reason,
                action,
                ".git/plan.json",
            ])
            .output()
            .map_err(|e| e.to_string())
    }

    fn issued(&self) -> TestResult<(String, Value)> {
        let output = self.run("--out", "1")?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = std::fs::read(self.repo.0.join(".git/plan.json")).map_err(|e| e.to_string())?;
        let lines = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
        let tree = self
            .repo
            .git(&["rev-parse", &format!("{}^{{tree}}", self.head)])?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        assert!(lines.lines().any(|line| line
            == format!(
                "plan_identity=plan-v1:example/project:{}:{}:{}:7788:1:{hash}",
                self.protected,
                self.head,
                tree.trim()
            )));
        Ok((
            lines,
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        ))
    }
}

fn refused(output: Output, reason: &str) {
    assert!(!output.status.success(), "{output:?}");
    assert!(
        output.stdout.is_empty(),
        "refusal published selection outputs"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(reason),
        "{output:?}"
    );
}

#[test]
fn empty_diff_from_any_landed_prefix_keeps_editor_proof() -> TestResult {
    for advance in [false, true] {
        let (repo, protected) = fixture()?;
        if advance {
            write(&repo, "other.rs", "retained\n")?;
            commit(&repo, "earlier (#6)")?;
        }
        write(&repo, "input.rs", "edited\n")?;
        let base = commit(&repo, "edit (#7)")?;
        write(&repo, "input.rs", "original\n")?;
        let head = commit(&repo, "revert (#8)")?;
        repo.git(&["checkout", "-q", "--detach", &protected])?;
        let (_, plan) = Request {
            repo: &repo,
            protected: &protected,
            base: &base,
            head: &head,
            constituents: json!([member(8)]),
        }
        .issued()?;
        assert_eq!(plan["expected_results"]["vscode-e2e"], "success");
        assert_eq!(plan["selection"]["rust"], true);
    }
    Ok(())
}

#[test]
fn pending_edit_revert_behind_docs_tip_cannot_hide_required_jobs() -> TestResult {
    let (repo, protected) = fixture()?;
    repo.git(&["mv", "input.rs", "README.md"])?;
    write(&repo, "editors/vscode/src/extension.ts", "provisional\n")?;
    let first = commit(&repo, "pending source (#7)")?;
    repo.git(&["mv", "README.md", "input.rs"])?;
    repo.git(&["rm", "-q", "editors/vscode/src/extension.ts"])?;
    let base = commit(&repo, "pending revert (#8)")?;
    write(&repo, "docs/guide.md", "Markdown tip\n")?;
    let head = commit(&repo, "documentation (#9)")?;
    assert_eq!(
        repo.git(&["diff", "--name-only", &protected, &head])?
            .trim(),
        "docs/guide.md"
    );
    repo.git(&["checkout", "-q", "--detach", &protected])?;
    let request = Request {
        repo: &repo,
        protected: &protected,
        base: &base,
        head: &head,
        constituents: json!([member(9)]),
    };
    let (lines, plan) = request.issued()?;
    assert_eq!(plan["version"], "plan-v1");
    assert_eq!(plan["pending_prs"], json!([7, 8, 9]));
    assert_eq!(plan["constituents"], request.constituents);
    assert_eq!(
        plan["expected_results"],
        json!({"rust-github":"success","rust-github-tests":"success","docs-gate":"skipped","vscode-e2e":"success"})
    );
    assert!(
        lines.contains("rust=true\n")
            && lines.contains("vscode=true\n")
            && lines.contains("docs_only=false\n")
    );
    let entries = plan["scope"]["entries"].as_array().ok_or("no entries")?;
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["head"], first);
    assert!(
        entries[0]["changes"]
            .as_array()
            .ok_or("changes")?
            .contains(&json!({"status":"D","path":"input.rs"}))
    );
    let verified = request.run("--verify", "1")?;
    assert!(verified.status.success(), "{verified:?}");
    assert_eq!(lines.as_bytes(), verified.stdout);
    refused(request.run("--verify", "2")?, "plan differs");
    refused(
        request.event(
            "--verify",
            "1",
            "merge_group",
            "mechanical_relocation_admitted",
        )?,
        "isolated queue composition",
    );
    let mut forged = plan;
    forged["expected_results"]["rust-github-tests"] = json!("skipped");
    write(&repo, ".git/plan.json", &forged.to_string())?;
    refused(request.run("--verify", "1")?, "plan differs");
    Ok(())
}

#[test]
fn complete_current_membership_and_accepted_controller_are_required() -> TestResult {
    let (repo, protected) = fixture()?;
    write(&repo, "docs/status/SUPPORT_TIERS.md", "registry\n")?;
    let base = commit(&repo, "registry (#11)")?;
    write(&repo, "changelog.d/tip.md", "docs\n")?;
    let head = commit(&repo, "tip (#12)")?;
    repo.git(&["checkout", "-q", "--detach", &protected])?;
    let mut request = Request {
        repo: &repo,
        protected: &protected,
        base: &base,
        head: &head,
        constituents: json!([member(12)]),
    };
    let (lines, plan) = request.issued()?;
    assert_eq!(
        plan["expected_results"],
        json!({"rust-github":"skipped","rust-github-tests":"skipped","docs-gate":"success","vscode-e2e":"skipped"})
    );
    assert!(lines.contains("docs_markdown=true\n") && lines.contains("docs_capability=true\n"));
    request.protected = &base;
    refused(request.run("--verify", "1")?, "controller");
    request.protected = &protected;
    request.base = &protected;
    refused(request.run("--verify", "1")?, "constituent count");
    request.constituents = json!([member(12), member(11)]);
    refused(request.run("--verify", "1")?, "constituent order");
    request.constituents = json!([member(11), member(12)]);
    std::fs::remove_file(repo.0.join(".git/plan.json")).map_err(|e| e.to_string())?;
    let (_, full) = request.issued()?;
    assert_eq!(full["selection"]["rust"], true);
    request.constituents[1]["queue_entry"] = json!("QE_11");
    refused(request.run("--verify", "1")?, "queue entry");
    Ok(())
}

#[test]
fn manual_and_history_sync_bind_their_actual_git_shapes() -> TestResult {
    let (repo, protected) = fixture()?;
    write(&repo, "README.md", "documentation only\n")?;
    let candidate = commit(&repo, "imported source")?;
    let integration = repo.git(&[
        "commit-tree",
        "HEAD^{tree}",
        "-p",
        &protected,
        "-p",
        &candidate,
        "-m",
        "preview",
    ])?;
    repo.git(&["checkout", "-q", "--detach", &protected])?;
    let mut request = Request {
        repo: &repo,
        protected: &protected,
        base: &protected,
        head: integration.trim(),
        constituents: json!([]),
    };
    let history = request.event("--out", "1", "pull_request", "history_sync_admitted")?;
    assert!(history.status.success(), "{history:?}");
    let plan: Value = serde_json::from_slice(
        &std::fs::read(repo.0.join(".git/plan.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(plan["pr_delta"]["head"], candidate);
    assert_eq!(plan["selection"]["rust"], true);
    assert_eq!(plan["selection"]["docs_only"], false);
    refused(
        request.event(
            "--verify",
            "1",
            "pull_request",
            "candidate_current_unique_bounded",
        )?,
        "plan differs",
    );
    refused(
        request.event(
            "--verify",
            "1",
            "workflow_dispatch",
            "non_pull_request_invocation",
        )?,
        "contradictory",
    );
    request.head = &protected;
    std::fs::remove_file(repo.0.join(".git/plan.json")).map_err(|e| e.to_string())?;
    let dispatch = request.event(
        "--out",
        "1",
        "workflow_dispatch",
        "non_pull_request_invocation",
    )?;
    assert!(dispatch.status.success(), "{dispatch:?}");
    let lines = String::from_utf8(dispatch.stdout).map_err(|e| e.to_string())?;
    assert!(lines.contains("rust=true\n") && lines.contains("vscode=false\n"));
    Ok(())
}
