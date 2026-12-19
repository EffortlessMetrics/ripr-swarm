#[path = "common/executable_index.rs"]
mod executable_index;

#[path = "../test_support.rs"]
mod test_support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "common/git_environment.rs"]
mod git_environment;

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if from.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
        for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from, to).map_err(|e| e.to_string())?;
    }
    Ok(())
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self, String> {
        let source = test_support::workspace_root()?;
        let root = test_support::scratch("policy-frontdoor")?;
        Self::from_paths(
            &source,
            root,
            &[
                "Cargo.toml",
                "Cargo.lock",
                "rust-toolchain.toml",
                "tools/repo-policy",
                "xtask/src/main.rs",
                "xtask/src/policy/user_text.rs",
                ".github",
                ".agents",
                ".claude",
                "AGENTS.md",
                "AGENTS.override.md",
                "CLAUDE.md",
                "GEMINI.md",
                "docs/ARCHITECTURE.md",
                "docs/PR_AUTOMATION.md",
                "docs/agent-context/review-conversations.md",
                "policy",
                "fixtures/boundary_gap/expected",
            ],
        )
    }
    fn from_paths(source: &Path, root: PathBuf, paths: &[&str]) -> Result<Self, String> {
        let fixture = Self(root);
        for path in paths {
            copy(&source.join(path), &fixture.0.join(path))?;
        }
        Ok(fixture)
    }
    fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new("git");
        command.args(args).current_dir(&self.0);
        git_environment::isolate_git_environment(&mut command);
        let output = command.output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "fixture git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
    fn executable() -> Result<Self, String> {
        let fixture = Self::new()?;
        executable_index::initialize(&fixture.0, |args| fixture.git(args).map(|_| ()))?;
        Ok(fixture)
    }
    fn command(&self, argument: &str) -> Result<Command, String> {
        let mut command = Command::new(test_support::policy_binary(env!(
            "CARGO_BIN_EXE_repo-policy"
        ))?);
        command.arg(argument).current_dir(&self.0);
        git_environment::isolate_git_environment(&mut command);
        command.env(
            "GIT_CEILING_DIRECTORIES",
            self.0.parent().unwrap_or(&self.0),
        );
        Ok(command)
    }
    fn run(&self, command: &str) -> Result<Output, String> {
        self.command(command)?.output().map_err(|e| e.to_string())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("retain fixture {}: {e}", self.0.display());
        }
    }
}

#[test]
fn retired_unpinned_action_allowlist_cannot_be_reopened() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let baseline = fixture.run("check-workflows")?;
    assert!(
        baseline.status.success(),
        "positive control: {}",
        String::from_utf8_lossy(&baseline.stderr)
    );
    let ledger = fixture.0.join(repo_policy::UNPINNED_ACTION_ALLOWLIST);
    let original = std::fs::read_to_string(&ledger).map_err(|e| e.to_string())?;
    let workflow = fixture.0.join(".github/workflows/future-clippy.yml");
    let pinned_workflow = std::fs::read_to_string(&workflow).map_err(|e| e.to_string())?;
    for (label, reference, count, restore_tag) in [
        ("zero-count stale row", "retired", 0, false),
        ("positive-count stale row", "retired", 1, false),
        ("restored action and matching row", "v2", 1, true),
    ] {
        let text = if restore_tag {
            let pinned = "Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2";
            assert!(pinned_workflow.contains(pinned), "restored-tag setup");
            pinned_workflow.replace(pinned, "Swatinem/rust-cache@v2")
        } else {
            pinned_workflow.clone()
        };
        std::fs::write(&workflow, text).map_err(|e| e.to_string())?;
        std::fs::write(
            &ledger,
            format!(
                "{original}\n.github/workflows/future-clippy.yml|Swatinem/rust-cache@{reference}|{count}|regression control\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        let output = fixture.run("check-workflows")?;
        assert!(!output.status.success(), "{label} reopened the allowlist");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("must remain empty after burn-down"),
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[test]
fn nested_frontdoors_use_runtime_workspace_root() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let nested = fixture.0.join("tools/repo-policy/src");
    for command in [
        "check-workflows",
        "check-agent-skills",
        "preflight",
        "verify-preflight",
    ] {
        let root_output = fixture.run(command)?;
        assert!(
            root_output.status.success(),
            "{}",
            String::from_utf8_lossy(&root_output.stderr)
        );
        let nested_output = fixture
            .command(command)?
            .current_dir(&nested)
            .output()
            .map_err(|e| e.to_string())?;
        assert!(
            nested_output.status.success(),
            "{}",
            String::from_utf8_lossy(&nested_output.stderr)
        );
        assert_eq!(nested_output.stdout, root_output.stdout);
        assert_eq!(nested_output.stderr, root_output.stderr);
    }
    assert!(
        fixture
            .0
            .join("target/ripr/reports/policy-preflight.json")
            .is_file()
    );
    assert!(!nested.join("target").exists());
    let incidental = fixture.0.join("scratch/nested");
    std::fs::create_dir_all(&incidental).map_err(|e| e.to_string())?;
    for (file, text) in [
        ("Cargo.lock", "incidental lock"),
        ("rust-toolchain.toml", "incidental override"),
        ("Cargo.toml", "[package]\nname = \"nested\"\n"),
    ] {
        std::fs::write(incidental.join(file), text).map_err(|e| e.to_string())?;
    }
    assert!(
        fixture
            .command("preflight")?
            .current_dir(&incidental)
            .output()
            .map_err(|e| e.to_string())?
            .status
            .success()
    );
    assert!(!incidental.join("target").exists());
    std::fs::write(
        fixture.0.join(".github/workflows/broken.yml"),
        "jobs:\n  broken:\n    steps:\n      - run: echo broken\n",
    )
    .map_err(|e| e.to_string())?;
    for command in ["check-workflows", "preflight", "verify-preflight"] {
        let root_output = fixture.run(command)?;
        let nested_output = fixture
            .command(command)?
            .current_dir(&nested)
            .output()
            .map_err(|e| e.to_string())?;
        assert!(!root_output.status.success());
        assert_eq!(nested_output.status.code(), root_output.status.code());
        assert_eq!(nested_output.stderr, root_output.stderr);
    }
    assert!(
        !fixture
            .0
            .join("target/ripr/reports/policy-preflight.json")
            .exists()
    );
    std::fs::remove_file(fixture.0.join(".github/workflows/broken.yml"))
        .map_err(|e| e.to_string())?;
    let skill = fixture.0.join(".agents/skills/build-candidate/SKILL.md");
    let original = std::fs::read_to_string(&skill).map_err(|e| e.to_string())?;
    std::fs::write(
        &skill,
        original.replace(
            "candidate_contract:one_writer_worktree",
            "candidate_contract:wrong_writer",
        ),
    )
    .map_err(|e| e.to_string())?;
    for command in ["check-agent-skills", "preflight"] {
        let root_output = fixture.run(command)?;
        let nested_output = fixture
            .command(command)?
            .current_dir(&nested)
            .output()
            .map_err(|e| e.to_string())?;
        assert!(!root_output.status.success());
        assert_eq!(nested_output.status.code(), root_output.status.code());
        assert_eq!(nested_output.stdout, root_output.stdout);
        assert_eq!(nested_output.stderr, root_output.stderr);
    }
    std::fs::write(skill, original).map_err(|e| e.to_string())?;
    assert!(fixture.run("preflight")?.status.success());
    let source = fixture.0.join("tools/repo-policy/src/main.rs");
    let mut bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
    bytes.extend_from_slice(b"\n// deliberate stale source control\n");
    std::fs::write(source, bytes).map_err(|e| e.to_string())?;
    let output = fixture
        .command("preflight")?
        .current_dir(&nested)
        .output()
        .map_err(|e| e.to_string())?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("stale or belongs to a different source tree")
    );
    assert!(
        !fixture
            .0
            .join("target/ripr/reports/policy-preflight.json")
            .exists()
    );
    Ok(())
}

#[test]
fn damaged_workspace_and_outside_directory_do_not_use_enclosing_source() -> Result<(), String> {
    let fixture = Fixture::new()?;
    assert!(fixture.run("preflight")?.status.success());
    std::fs::remove_file(fixture.0.join("tools/repo-policy/Cargo.toml"))
        .map_err(|e| e.to_string())?;
    let output = fixture
        .command("preflight")?
        .current_dir(fixture.0.join("tools/repo-policy/src"))
        .output()
        .map_err(|e| e.to_string())?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("stale or belongs to a different source tree")
    );
    assert!(
        !fixture
            .0
            .join("target/ripr/reports/policy-preflight.json")
            .exists()
    );
    let manifest = fixture.0.join("Cargo.toml");
    let original = std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
    assert!(original.contains("[workspace]\n"));
    std::fs::remove_dir_all(fixture.0.join("tools/repo-policy")).map_err(|e| e.to_string())?;
    let receipt = fixture.0.join("target/ripr/reports/policy-preflight.json");
    for header in [
        "[workspace] # comment",
        "[ workspace ] # comment",
        "[\"workspace\"] # comment",
        "['workspace'] # comment",
    ] {
        std::fs::write(
            &manifest,
            original.replace("[workspace]\n", &format!("{header}\n")),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(&receipt, "obsolete control receipt").map_err(|e| e.to_string())?;
        let output = fixture
            .command("preflight")?
            .current_dir(fixture.0.join(".agents"))
            .output()
            .map_err(|e| e.to_string())?;
        assert!(
            !output.status.success(),
            "damaged workspace skipped: {header}"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("policy source identity:"));
        assert!(
            !receipt.exists(),
            "damaged workspace retained its receipt: {header}"
        );
    }
    let filesystem_root = Path::new(std::path::MAIN_SEPARATOR_STR);
    assert!(
        !filesystem_root.join("Cargo.toml").exists(),
        "outside control requires a filesystem root without a workspace"
    );
    let output = fixture
        .command("check-workflows")?
        .current_dir(filesystem_root)
        .output()
        .map_err(|e| e.to_string())?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("policy workspace root not found"));
    Ok(())
}

#[test]
fn real_frontdoors_accept_then_reject_workflow_and_agent_contracts() -> Result<(), String> {
    let fixture = Fixture::new()?;
    for command in ["check-workflows", "check-agent-skills"] {
        let output = fixture.run(command)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let path = fixture.0.join(".github/workflows/broken.yml");
    std::fs::write(
        &path,
        "jobs:\n  broken:\n    steps:\n      - run: echo broken\n",
    )
    .map_err(|e| e.to_string())?;
    let output = fixture.run("check-workflows")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("missing workflow budget for .github/workflows/broken.yml")
    );
    std::fs::remove_file(path).map_err(|e| e.to_string())?;
    let path = fixture.0.join(".agents/skills/build-candidate/SKILL.md");
    let original = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    std::fs::write(
        &path,
        original.replace(
            "candidate_contract:one_writer_worktree",
            "candidate_contract:wrong_writer",
        ),
    )
    .map_err(|e| e.to_string())?;
    let output = fixture.run("check-agent-skills")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(
            &std::fs::read(fixture.0.join("target/ripr/reports/agent-skills.json"))
                .map_err(|e| e.to_string())?
        )
        .contains("candidate_contract:one_writer_worktree")
    );
    Ok(())
}

#[test]
fn missing_and_unreadable_required_policy_inputs_fail() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let path = fixture.0.join("policy/workflow_allowlist.txt");
    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    let output = fixture.run("check-workflows")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("failed to read policy/workflow_allowlist.txt")
    );
    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
    let output = fixture.run("check-workflows")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("failed to read policy/workflow_allowlist.txt")
    );
    std::fs::remove_file(fixture.0.join("AGENTS.md")).map_err(|e| e.to_string())?;
    assert!(!fixture.run("check-agent-skills")?.status.success());
    std::fs::create_dir(fixture.0.join("AGENTS.md")).map_err(|e| e.to_string())?;
    assert!(!fixture.run("check-agent-skills")?.status.success());
    Ok(())
}

#[test]
fn gemini_route_controls_invalidate_preflight() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let pointer = fixture.0.join("GEMINI.md");
    let valid = "@./AGENTS.md\n";
    let check = || -> Result<String, String> {
        let output = fixture.run("check-agent-skills")?;
        assert!(!output.status.success());
        assert!(!fixture.run("verify-preflight")?.status.success());
        std::fs::read_to_string(fixture.0.join("target/ripr/reports/agent-skills.md"))
            .map_err(|error| error.to_string())
    };
    let preflight = fixture.run("preflight")?;
    assert!(
        preflight.status.success(),
        "{}",
        String::from_utf8_lossy(&preflight.stderr)
    );
    assert!(fixture.run("verify-preflight")?.status.success());

    std::fs::remove_file(&pointer).map_err(|error| error.to_string())?;
    assert!(check()?.contains("gemini: GEMINI.md unreadable"));
    for invalid in [
        "@./AGENTS.override.md\n",
        "@./AGENTS.md\n@./CLAUDE.md\n",
        "`@./AGENTS.md`\n",
        "@./AGENTS.md\nA second policy body.\n",
    ] {
        std::fs::write(&pointer, invalid).map_err(|error| error.to_string())?;
        assert!(check()?.contains("gemini: GEMINI.md must contain only @./AGENTS.md"));
    }
    std::fs::write(&pointer, "@./AGENTS.md\r\n").map_err(|error| error.to_string())?;
    assert!(fixture.run("check-agent-skills")?.status.success());
    assert!(!fixture.run("verify-preflight")?.status.success());
    std::fs::write(&pointer, valid).map_err(|error| error.to_string())?;

    let gemini = fixture.0.join(".gemini");
    let settings = gemini.join("settings.json");
    let skills = gemini.join("skills");
    std::fs::create_dir(&gemini).map_err(|error| error.to_string())?;
    std::fs::write(&settings, "{}").map_err(|error| error.to_string())?;
    assert!(check()?.contains("gemini: .gemini/settings.json conflicts"));
    std::fs::remove_file(&settings).map_err(|error| error.to_string())?;
    std::fs::create_dir(&skills).map_err(|error| error.to_string())?;
    assert!(check()?.contains("gemini: .gemini/skills conflicts"));
    std::fs::remove_dir(&skills).map_err(|error| error.to_string())?;
    assert!(fixture.run("check-agent-skills")?.status.success());
    assert!(fixture.run("verify-preflight")?.status.success());
    Ok(())
}

#[test]
fn agent_root_contract_changes_invalidate_preflight_and_refuse() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let baseline = fixture.run("preflight")?;
    assert!(
        baseline.status.success(),
        "positive preflight: {}",
        String::from_utf8_lossy(&baseline.stderr)
    );
    assert!(fixture.run("verify-preflight")?.status.success());
    let owner_path = fixture.0.join("xtask/src/main.rs");
    let owner = std::fs::read_to_string(&owner_path).map_err(|error| error.to_string())?;
    let declaration = "const PRECOMMIT_GATE_COMMANDS: &[&str] = &[";
    assert_eq!(
        owner.matches(declaration).count(),
        1,
        "canonical owner setup"
    );
    let changed = owner.replace(
        declaration,
        &format!("{declaration}\n    \"check-future-required-gate\","),
    );
    std::fs::write(&owner_path, changed).map_err(|error| error.to_string())?;
    assert!(!fixture.run("verify-preflight")?.status.success());
    assert!(!fixture.run("check-agent-skills")?.status.success());
    let report_path = fixture.0.join("target/ripr/reports/agent-skills.json");
    let report = std::fs::read_to_string(&report_path).map_err(|error| error.to_string())?;
    for root in ["AGENTS.md", "CLAUDE.md"] {
        assert!(report.contains(&format!(
            "{root} omits required precommit gate check-future-required-gate"
        )));
    }
    std::fs::write(&owner_path, owner).map_err(|error| error.to_string())?;
    assert!(fixture.run("verify-preflight")?.status.success());

    let claude_path = fixture.0.join("CLAUDE.md");
    let claude = std::fs::read_to_string(&claude_path).map_err(|error| error.to_string())?;
    let clause = "Do not promote static evidence to";
    assert_eq!(claude.matches(clause).count(), 1, "evidence mutation setup");
    std::fs::write(
        &claude_path,
        claude.replace(clause, "Promote static evidence to"),
    )
    .map_err(|error| error.to_string())?;
    assert!(!fixture.run("verify-preflight")?.status.success());
    assert!(!fixture.run("check-agent-skills")?.status.success());
    let report = std::fs::read_to_string(&report_path).map_err(|error| error.to_string())?;
    assert!(report.contains("CLAUDE.md shared evidence contract differs from AGENTS.md"));
    std::fs::write(&claude_path, claude).map_err(|error| error.to_string())?;
    assert!(fixture.run("check-agent-skills")?.status.success());
    assert!(fixture.run("verify-preflight")?.status.success());
    Ok(())
}

#[test]
fn shared_conversation_route_inputs_are_required_in_frontdoor_fixture() -> Result<(), String> {
    for path in [
        "docs/PR_AUTOMATION.md",
        "docs/agent-context/review-conversations.md",
    ] {
        let fixture = Fixture::new()?;
        assert!(fixture.run("check-agent-skills")?.status.success());
        std::fs::remove_file(fixture.0.join(path)).map_err(|e| e.to_string())?;
        let output = fixture.run("check-agent-skills")?;
        assert!(!output.status.success(), "missing {path} must fail");
        let report = std::fs::read_to_string(fixture.0.join("target/ripr/reports/agent-skills.md"))
            .map_err(|e| e.to_string())?;
        assert!(report.contains(&format!("{path} unreadable")), "{report}");
    }
    Ok(())
}

#[test]
fn retained_binary_rejects_changed_implementation_and_wrong_source() -> Result<(), String> {
    let fixture = Fixture::new()?;
    assert!(fixture.run("preflight")?.status.success());
    let receipt = fixture.0.join("target/ripr/reports/policy-preflight.json");
    assert!(receipt.exists());
    let path = fixture.0.join("tools/repo-policy/src/agent_skills.rs");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{text}\n// changed implementation\n"))
        .map_err(|e| e.to_string())?;
    let output = fixture.run("check-agent-skills")?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("policy executable is stale"));
    let output = fixture.run("preflight")?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("policy executable is stale"));
    assert!(
        !receipt.exists(),
        "stale producer retained a success receipt"
    );
    std::fs::remove_file(path).map_err(|e| e.to_string())?;
    assert!(!fixture.run("check-workflows")?.status.success());
    Ok(())
}

#[test]
fn preflight_receipt_rejects_changed_ignored_inputs_missing_and_failed_producers()
-> Result<(), String> {
    let fixture = Fixture::new()?;
    let output = fixture.run("preflight")?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(fixture.run("verify-preflight")?.status.success());
    let receipt = fixture.0.join("target/ripr/reports/policy-preflight.json");
    // This file is outside any Git inventory; it must still invalidate proof.
    std::fs::write(
        fixture.0.join(".github/workflows/ignored.yml"),
        "jobs: {}\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(!fixture.run("verify-preflight")?.status.success());
    assert!(!fixture.run("preflight")?.status.success());
    assert!(
        !receipt.exists(),
        "failed producer retained a success receipt"
    );
    std::fs::remove_file(fixture.0.join(".github/workflows/ignored.yml"))
        .map_err(|e| e.to_string())?;
    assert!(!fixture.run("verify-preflight")?.status.success());
    assert!(fixture.run("preflight")?.status.success());
    std::fs::write(&receipt, "{\"schema\":1,\"checks\":[]}\n").map_err(|e| e.to_string())?;
    assert!(!fixture.run("verify-preflight")?.status.success());
    Ok(())
}

#[test]
fn partial_fixture_is_removed_after_copy_error() -> Result<(), String> {
    let source = Fixture::new()?;
    let root = source.0.join("partial-copy");
    let missing = "missing-copy-input";
    assert!(!source.0.join(missing).exists());
    assert!(source.0.join("Cargo.toml").is_file());
    let result = Fixture::from_paths(&source.0, root.clone(), &["Cargo.toml", missing]);
    assert!(
        result.is_err(),
        "missing source must fail after copying Cargo.toml"
    );
    assert!(
        !root.exists(),
        "failed copy retained its partial destination"
    );
    Ok(())
}

#[test]
fn runtime_compiler_selection_rejects_a_changed_compiler() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let run = |compiler: &std::ffi::OsStr| {
        fixture
            .command("preflight")?
            .env("RUSTC", compiler)
            .output()
            .map_err(|e| e.to_string())
    };
    let output = run(std::ffi::OsStr::new("rustc"))?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt = fixture.0.join("target/ripr/reports/policy-preflight.json");
    assert!(receipt.is_file());
    let output = run(test_support::policy_binary(env!("CARGO_BIN_EXE_repo-policy"))?.as_os_str())?;
    assert!(
        !output.status.success(),
        "changed RUSTC must invalidate the producer"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("xtask: policy executable toolchain differs")
    );
    assert!(
        !receipt.exists(),
        "changed compiler retained a success receipt"
    );
    Ok(())
}

#[test]
fn unavailable_compiler_reports_executable_and_recovery() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let empty_path = fixture.0.join("empty-path");
    std::fs::create_dir(&empty_path).map_err(|e| e.to_string())?;
    let missing_compiler = empty_path.join("missing-rustc");
    for compiler in [None, Some(missing_compiler.as_os_str())] {
        assert!(fixture.run("preflight")?.status.success());
        let receipt = fixture.0.join("target/ripr/reports/policy-preflight.json");
        assert!(receipt.is_file());
        let mut command = fixture.command("preflight")?;
        command.env("PATH", &empty_path).env_remove("RUSTC");
        if let Some(compiler) = compiler {
            command.env("RUSTC", compiler);
        }
        let output = command.output().map_err(|e| e.to_string())?;
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        let selected = compiler.unwrap_or_else(|| std::ffi::OsStr::new("rustc"));
        assert!(
            error.contains(&format!("could not execute {selected:?} -vV:")),
            "{error}"
        );
        assert!(
            error.contains("repository-pinned Rust toolchain"),
            "{error}"
        );
        assert!(error.contains("rust-toolchain.toml"), "{error}");
        assert!(
            error
                .trim_end()
                .ends_with("; rerun with cargo policy preflight"),
            "{error}"
        );
        assert!(!error.contains("toolchain differs"), "{error}");
        assert!(!receipt.exists(), "unavailable compiler retained a receipt");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_executable_compiler_preserves_permission_error() -> Result<(), String> {
    let fixture = Fixture::new()?;
    // A directory cannot be executed, even when the test runs as root.
    let compiler = fixture.0.join("compiler-directory");
    std::fs::create_dir(&compiler).map_err(|e| e.to_string())?;
    let output = fixture
        .command("preflight")?
        .env("RUSTC", &compiler)
        .output()
        .map_err(|e| e.to_string())?;
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&format!(
            "could not execute {:?} -vV:",
            compiler.as_os_str()
        )),
        "{error}"
    );
    assert!(error.contains("Permission denied"), "{error}");
    assert!(!error.contains("not found"), "{error}");
    assert!(!error.contains("toolchain differs"), "{error}");
    Ok(())
}

#[test]
fn usage_lists_the_receipt_verification_frontdoor() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let output = fixture.run("unknown-command")?;
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.starts_with("xtask: usage:"));
    assert!(error.contains("verify-preflight"));
    Ok(())
}

#[test]
fn executable_frontdoor_matches_predecessor_decisions_and_report_bytes() -> Result<(), String> {
    let fixture = Fixture::executable()?;
    let allowlist = fixture.0.join("policy/executable_allowlist.txt");
    let report = fixture.0.join("target/ripr/reports/executable-files.md");
    for (case, rows, expected) in [
        (
            "allowed",
            "allowed\ndemoted\nunregistered\n",
            include_str!("executable-files/allowed.md"),
        ),
        (
            "unregistered",
            "allowed\ndemoted\n",
            include_str!("executable-files/unregistered.md"),
        ),
        (
            "missing",
            "allowed\ndemoted\nunregistered\ndeleted\n",
            include_str!("executable-files/missing.md"),
        ),
        (
            "demoted",
            "allowed\ndemoted\nunregistered\n",
            include_str!("executable-files/demoted.md"),
        ),
        (
            "mixed_order",
            "z-missing\nallowed\ndemoted\na-missing\n",
            include_str!("executable-files/mixed_order.md"),
        ),
    ] {
        if case == "demoted" {
            fixture.git(&["update-index", "--chmod=-x", "demoted"])?;
        }
        std::fs::write(&allowlist, rows).map_err(|e| e.to_string())?;
        let output = fixture.run("check-executable-files")?;
        assert_eq!(
            output.status.success(),
            case == "allowed",
            "case {case}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read(&report).map_err(|e| e.to_string())?,
            expected.as_bytes(),
            "case {case}"
        );
        if case == "allowed" {
            assert_eq!(
                output.stdout,
                b"check-executable-files: pass (target/ripr/reports/executable-files.md)\n"
            );
            assert!(output.stderr.is_empty());
        } else {
            assert!(output.stdout.is_empty());
            assert!(String::from_utf8_lossy(&output.stderr).starts_with("xtask: check-executable-files failed; see target/ripr/reports/executable-files.md\n"));
        }
        let nested = fixture
            .command("check-executable-files")?
            .current_dir(fixture.0.join("tools/repo-policy/src"))
            .output()
            .map_err(|e| e.to_string())?;
        assert_eq!(nested.status.code(), output.status.code());
        assert_eq!(nested.stdout, output.stdout);
        assert_eq!(nested.stderr, output.stderr);
    }
    std::fs::remove_file(&allowlist).map_err(|e| e.to_string())?;
    for name in ["allowed", "unregistered"] {
        fixture.git(&["update-index", "--chmod=-x", name])?;
    }
    assert!(fixture.run("check-executable-files")?.status.success());
    assert_eq!(
        std::fs::read(&report).map_err(|e| e.to_string())?,
        include_bytes!("executable-files/missing_optional.md")
    );
    std::fs::create_dir(&allowlist).map_err(|e| e.to_string())?;
    let output = fixture.run("check-executable-files")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("failed to read policy/executable_allowlist.txt")
    );
    std::fs::remove_dir(&allowlist).map_err(|e| e.to_string())?;
    std::fs::remove_dir_all(fixture.0.join(".git")).map_err(|e| e.to_string())?;
    let output = fixture.run("check-executable-files")?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("git ls-files --stage failed with"));
    Ok(())
}

#[test]
fn executable_policy_reads_index_modes_even_with_a_verified_two_check_receipt() -> Result<(), String>
{
    let fixture = Fixture::executable()?;
    std::fs::write(
        fixture.0.join("policy/executable_allowlist.txt"),
        "allowed\ndemoted\nunregistered\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(fixture.run("check-executable-files")?.status.success());
    let output = fixture.run("preflight")?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = fixture.0.join("target/ripr/reports/policy-preflight.json");
    let receipt = std::fs::read(&path).map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_slice(&receipt).map_err(|e| e.to_string())?;
    assert_eq!(
        value["checks"],
        serde_json::json!(["check-workflows", "check-agent-skills"])
    );
    let permissions = std::fs::metadata(fixture.0.join("demoted"))
        .map_err(|e| e.to_string())?
        .permissions();
    fixture.git(&["update-index", "--chmod=-x", "demoted"])?;
    assert!(
        fixture
            .git(&["ls-files", "--stage", "demoted"])?
            .starts_with("100644 ")
    );
    assert_eq!(
        std::fs::metadata(fixture.0.join("demoted"))
            .map_err(|e| e.to_string())?
            .permissions(),
        permissions
    );
    assert!(fixture.run("verify-preflight")?.status.success());
    assert_eq!(std::fs::read(&path).map_err(|e| e.to_string())?, receipt);
    let output = fixture.run("check-executable-files")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("demoted allowlist entry is stale: mode is 100644")
    );
    fixture.git(&["update-index", "--chmod=+x", "demoted"])?;
    assert!(fixture.run("check-executable-files")?.status.success());
    Ok(())
}

#[cfg(unix)]
#[test]
fn unstaged_filesystem_permissions_do_not_change_executable_policy() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::executable()?;
    std::fs::write(
        fixture.0.join("policy/executable_allowlist.txt"),
        "allowed\ndemoted\nunregistered\n",
    )
    .map_err(|e| e.to_string())?;
    let before = fixture.git(&["ls-files", "--stage"])?;
    assert!(before.contains("100755 "));
    assert!(fixture.run("check-executable-files")?.status.success());
    std::fs::set_permissions(
        fixture.0.join("ordinary"),
        std::fs::Permissions::from_mode(0o755),
    )
    .map_err(|e| e.to_string())?;
    std::fs::set_permissions(
        fixture.0.join("allowed"),
        std::fs::Permissions::from_mode(0o644),
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(fixture.git(&["ls-files", "--stage"])?, before);
    assert!(fixture.run("check-executable-files")?.status.success());
    fixture.git(&["update-index", "--chmod=+x", "ordinary"])?;
    let output = fixture.run("check-executable-files")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("checked-in executable file is not allowlisted: ordinary")
    );
    Ok(())
}

#[test]
fn executable_frontdoor_rejects_modified_implementation_and_wrong_source() -> Result<(), String> {
    let fixture = Fixture::executable()?;
    std::fs::write(
        fixture.0.join("policy/executable_allowlist.txt"),
        "allowed\ndemoted\nunregistered\n",
    )
    .map_err(|e| e.to_string())?;
    assert!(fixture.run("check-executable-files")?.status.success());
    for relative in ["tools/repo-policy/src/executable_files.rs", "Cargo.toml"] {
        let path = fixture.0.join(relative);
        let original = std::fs::read(&path).map_err(|e| e.to_string())?;
        let mut changed = original.clone();
        changed.extend_from_slice(b"\n// wrong-source control\n");
        std::fs::write(&path, changed).map_err(|e| e.to_string())?;
        let output = fixture.run("check-executable-files")?;
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("policy executable is stale or belongs to a different source tree")
        );
        std::fs::write(path, original).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn workflow_input_reuse_keeps_unbudgeted_nested_yaml_in_scratch_checks() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let baseline = fixture.run("check-workflows")?;
    assert!(
        baseline.status.success(),
        "{}",
        String::from_utf8_lossy(&baseline.stderr)
    );
    let report = fixture.0.join("target/ripr/reports/workflows.md");
    let original_report = std::fs::read(&report).map_err(|e| e.to_string())?;
    let nested = fixture.0.join(".github/workflows/nested");
    std::fs::create_dir(&nested).map_err(|e| e.to_string())?;
    let path = nested.join("unbudgeted.yaml");
    std::fs::write(
        &path,
        "jobs:\n  bad:\n    steps:\n      - run: find /mnt/ci-scratch -mtime +3 -delete\n",
    )
    .map_err(|e| e.to_string())?;
    let failed = fixture.run("check-workflows")?;
    assert!(!failed.status.success());
    let error = String::from_utf8_lossy(&failed.stderr);
    assert!(
        error.contains("missing workflow budget for .github/workflows/nested/unbudgeted.yaml"),
        "{error}"
    );
    assert!(
        error.contains(
            ".github/workflows/nested/unbudgeted.yaml:4: selects /mnt/ci-scratch entries by age"
        ),
        "{error}"
    );
    // A non-YAML file must not enter either workflow denominator.
    std::fs::rename(&path, nested.join("unbudgeted.txt")).map_err(|e| e.to_string())?;
    let restored = fixture.run("check-workflows")?;
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    assert_eq!(
        std::fs::read(report).map_err(|e| e.to_string())?,
        original_report
    );
    Ok(())
}

#[test]
fn workflow_input_reuse_propagates_discovery_and_action_read_errors() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let workflows = fixture.0.join(".github/workflows");
    let saved = fixture.0.join(".github/saved-workflows");
    std::fs::rename(&workflows, &saved).map_err(|e| e.to_string())?;
    let output = fixture.run("check-workflows")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("failed to inspect .github/workflows")
    );
    std::fs::rename(saved, workflows).map_err(|e| e.to_string())?;
    let action = fixture
        .0
        .join(repo_policy::ci_scratch::SCRATCH_LEASE_ACTION_PATH);
    let saved = action.with_extension("saved");
    std::fs::rename(&action, &saved).map_err(|e| e.to_string())?;
    std::fs::create_dir(&action).map_err(|e| e.to_string())?;
    let output = fixture.run("check-workflows")?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("failed to read .github/actions/ci-scratch-lease/action.yml")
    );
    Ok(())
}

#[test]
fn user_text_frontdoor_uses_the_judge_not_the_foreign_matcher() -> Result<(), String> {
    let judge = Fixture::new()?;
    let subject = Fixture(test_support::scratch("user-text-subject")?);
    for dir in [
        "policy",
        "fixtures/example/expected",
        "crates/ripr/src/lsp",
        "xtask/src/policy",
    ] {
        std::fs::create_dir_all(subject.0.join(dir)).map_err(|e| e.to_string())?;
    }
    std::fs::write(subject.0.join(".gitignore"), "target/\n").map_err(|e| e.to_string())?;
    let golden = subject.0.join("fixtures/example/expected/human.txt");
    let matcher = subject.0.join("xtask/src/policy/user_text.rs");
    std::fs::write(
        subject.0.join("policy/user-text-baseline.toml"),
        "schema_version = \"1.0\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(&golden, "plain words\n").map_err(|e| e.to_string())?;
    std::fs::copy(judge.0.join("xtask/src/policy/user_text.rs"), &matcher)
        .map_err(|e| e.to_string())?;
    let lsp: String = (0..250)
        .map(|n| format!("const F{n}: &str = \"plain words number {n}\";\n"))
        .collect();
    std::fs::write(subject.0.join("crates/ripr/src/lsp/text.rs"), lsp)
        .map_err(|e| e.to_string())?;
    subject.git(&["init", "-q", "-b", "main"])?;
    subject.git(&["config", "user.name", "matcher-control"])?;
    subject.git(&["config", "user.email", "matcher@example.invalid"])?;
    subject.git(&["config", "commit.gpgsign", "false"])?;
    subject.git(&["add", "-A"])?;
    subject.git(&["commit", "-qm", "base"])?;
    let base = subject.git(&["rev-parse", "HEAD"])?;
    subject.git(&["checkout", "-qb", "candidate"])?;
    std::fs::write(subject.0.join("README.md"), "unrelated candidate change\n")
        .map_err(|e| e.to_string())?;
    subject.git(&["add", "-A"])?;
    subject.git(&["commit", "-qm", "clean candidate"])?;
    subject.git(&["checkout", "-q", "main"])?;
    subject.git(&["merge", "--no-ff", "candidate", "-qm", "clean integration"])?;
    let event = subject.0.join(".git/event.json");
    let run = |head: &str| -> Result<Output, String> {
        std::fs::write(
            &event,
            serde_json::to_vec(&serde_json::json!({
                "merge_group": {"base_sha": base.trim(), "head_sha": head.trim()}
            }))
            .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        judge
            .command("check-user-text")?
            .arg("--tree")
            .arg(&subject.0)
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_EVENT_NAME", "merge_group")
            .env("GITHUB_SHA", head.trim())
            .env("GITHUB_EVENT_PATH", &event)
            .output()
            .map_err(|e| e.to_string())
    };
    let clean = subject.git(&["rev-parse", "HEAD"])?;
    let passed = run(&clean)?;
    assert!(
        passed.status.success(),
        "{}",
        String::from_utf8_lossy(&passed.stderr)
    );
    assert!(String::from_utf8_lossy(&passed.stdout).contains("Status: pass"));
    let wrong_subject = run(&base)?;
    assert!(!wrong_subject.status.success());
    let wrong_report = String::from_utf8_lossy(&wrong_subject.stdout);
    assert!(
        wrong_report.contains("Status: fail")
            && wrong_report.contains("does not match event checkout"),
        "{wrong_report}"
    );
    subject.git(&["checkout", "-q", "candidate"])?;
    std::fs::write(&golden, "open the seam list\n").map_err(|e| e.to_string())?;
    let mut weakened = std::fs::read_to_string(&matcher).map_err(|e| e.to_string())?;
    let start = weakened
        .find("const BANNED:")
        .ok_or("missing matcher table")?;
    let end = weakened[start..].find("\n];").ok_or("missing table end")? + start + 3;
    weakened.replace_range(start..end, "const BANNED: &[Banned] = &[];");
    std::fs::write(&matcher, weakened).map_err(|e| e.to_string())?;
    subject.git(&["add", "-A"])?;
    subject.git(&["commit", "-qm", "weakened matcher and banned golden"])?;
    subject.git(&["checkout", "-qb", "bad-integration", base.trim()])?;
    subject.git(&["merge", "--no-ff", "candidate", "-qm", "bad integration"])?;
    let bad = subject.git(&["rev-parse", "HEAD"])?;
    let refused = run(&bad)?;
    assert!(!refused.status.success());
    let report = String::from_utf8_lossy(&refused.stdout);
    assert!(
        report.contains("Status: fail") && report.contains("seam"),
        "{report}"
    );
    assert!(String::from_utf8_lossy(&refused.stderr).contains("plain-language term count(s) rose"));
    std::fs::write(
        judge.0.join("xtask/src/policy/user_text.rs"),
        "stale judge source\n",
    )
    .map_err(|e| e.to_string())?;
    let stale = run(&bad)?;
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("policy executable is stale"));
    std::fs::remove_file(judge.0.join("xtask/src/policy/user_text.rs"))
        .map_err(|e| e.to_string())?;
    let missing = run(&bad)?;
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("policy source identity:"));
    Ok(())
}

const DOC_ROLE_PROPOSAL_PATH: &str = "docs/proposals/nested/RIPR-PROP-9000-doc-role-fixture.md";
const DOC_ROLE_ADR_PATH: &str = "docs/adr/nested/9000-doc-role-fixture.md";
const DOC_ROLE_PROPOSAL: &str = "\
# Fixture proposal
## Problem
A bounded problem.
## Success criteria
A discriminating check.
## Alternatives considered
Keep the existing checker.
## Risks
A missing section.
## Non-goals
Other document roles.
";
const DOC_ROLE_ADR: &str = "\
# Fixture decision
## Context
The existing contract.
## Decision
Retain its sections.
## Consequences
One shared checker.
## Alternatives Considered
Duplicating the checker.
";
const DOC_ROLE_PASS_REPORT: &str = concat!(
    "# check-doc-roles\n\nStatus: pass\n\n",
    "## Why This Matters\n\n",
    "Typed planning docs blur when role boundaries drift. Proposals should answer *why*; ADRs should record durable decisions. Required sections per role keep each doc to one job and keep the typed context graph reviewable.\n\n",
    "## Violations\n\nNone detected.\n\n",
    "## Rerun\n\n",
    "\x60\x60\x60bash\ncargo xtask check-doc-roles\n\x60\x60\x60\n",
);

fn doc_roles_fixture() -> Result<Fixture, String> {
    let fixture = Fixture::new()?;
    for (relative, text) in [
        (DOC_ROLE_PROPOSAL_PATH, DOC_ROLE_PROPOSAL),
        (DOC_ROLE_ADR_PATH, DOC_ROLE_ADR),
        ("docs/proposals/README.md", "index, not a proposal\n"),
        ("docs/proposals/notes.md", "not a RIPR-PROP record\n"),
        (
            "docs/proposals/RIPR-PROP-9001-not-markdown.txt",
            "not Markdown\n",
        ),
        ("docs/adr/README.md", "index, not an ADR\n"),
        ("docs/adr/notes.txt", "not Markdown\n"),
        (
            "docs/handoffs/unstructured.md",
            "handoffs remain out of scope\n",
        ),
    ] {
        let path = fixture.0.join(relative);
        std::fs::create_dir_all(path.parent().ok_or("doc-role fixture parent")?)
            .map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    Ok(fixture)
}

#[test]
fn doc_roles_frontdoor_preserves_scope_headings_and_report() -> Result<(), String> {
    let fixture = doc_roles_fixture()?;
    let report = fixture.0.join("target/ripr/reports/doc-roles.md");
    let output = fixture.run("check-doc-roles")?;
    assert!(
        output.status.success(),
        "positive control: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        b"check-doc-roles: pass (target/ripr/reports/doc-roles.md)\n"
    );
    assert_eq!(
        std::fs::read_to_string(&report).map_err(|e| e.to_string())?,
        DOC_ROLE_PASS_REPORT
    );
    assert!(
        !fixture
            .0
            .join("target/ripr/reports/policy-preflight.json")
            .exists(),
        "a standalone role check is not a policy preflight receipt"
    );
    let nested = fixture.0.join("tools/repo-policy/src");
    let nested_output = fixture
        .command("check-doc-roles")?
        .current_dir(&nested)
        .output()
        .map_err(|e| e.to_string())?;
    assert_eq!(nested_output.status.code(), output.status.code());
    assert_eq!(nested_output.stdout, output.stdout);
    assert_eq!(nested_output.stderr, output.stderr);
    assert!(!nested.join("target").exists());

    // Literal contract inventory, not the production required-headings helper.
    // Every removed heading must make the actual CLI fail after valid setup.
    for (relative, original, headings) in [
        (
            DOC_ROLE_PROPOSAL_PATH,
            DOC_ROLE_PROPOSAL,
            &[
                "## Problem",
                "## Success criteria",
                "## Alternatives considered",
                "## Risks",
                "## Non-goals",
            ][..],
        ),
        (
            DOC_ROLE_ADR_PATH,
            DOC_ROLE_ADR,
            &[
                "## Context",
                "## Decision",
                "## Consequences",
                "## Alternatives Considered",
            ][..],
        ),
    ] {
        let path = fixture.0.join(relative);
        for &heading in headings {
            assert_eq!(original.matches(heading).count(), 1, "control setup");
            std::fs::write(&path, original.replace(heading, "missing section"))
                .map_err(|e| e.to_string())?;
            let refused = fixture.run("check-doc-roles")?;
            assert!(!refused.status.success(), "{relative}: {heading}");
            assert!(refused.stdout.is_empty());
            let error = String::from_utf8_lossy(&refused.stderr);
            assert!(
                error.starts_with(
                    "xtask: check-doc-roles failed; see target/ripr/reports/doc-roles.md\n"
                ),
                "{error}"
            );
            assert!(
                error.contains(relative) && error.contains(heading),
                "{error}"
            );
            let failed_report = std::fs::read_to_string(&report).map_err(|e| e.to_string())?;
            assert!(failed_report.starts_with("# check-doc-roles\n\nStatus: fail\n"));
            assert!(
                failed_report.contains(relative) && failed_report.contains(heading),
                "{failed_report}"
            );
            std::fs::write(&path, original).map_err(|e| e.to_string())?;
        }
    }
    assert!(fixture.run("check-doc-roles")?.status.success());
    assert_eq!(
        std::fs::read_to_string(report).map_err(|e| e.to_string())?,
        DOC_ROLE_PASS_REPORT
    );
    Ok(())
}

#[test]
fn doc_roles_frontdoor_propagates_report_write_failure() -> Result<(), String> {
    let fixture = doc_roles_fixture()?;
    assert!(fixture.run("check-doc-roles")?.status.success());
    let relative = Path::new("target/ripr/reports/doc-roles.md");
    let report = fixture.0.join(relative);
    std::fs::remove_file(&report).map_err(|e| e.to_string())?;
    std::fs::create_dir(&report).map_err(|e| e.to_string())?;
    let refused = fixture.run("check-doc-roles")?;
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty(), "report failure printed success");
    let error = String::from_utf8_lossy(&refused.stderr).replace('\\', "/");
    if !error.contains("failed to write target/ripr/reports/doc-roles.md:") {
        return Err(format!("unexpected report write diagnostic: {error}"));
    }
    Ok(())
}

#[test]
fn doc_roles_frontdoor_rejects_changed_implementation_and_wrong_source() -> Result<(), String> {
    let fixture = doc_roles_fixture()?;
    assert!(fixture.run("check-doc-roles")?.status.success());
    let report = fixture.0.join("target/ripr/reports/doc-roles.md");
    let historical_report = std::fs::read(&report).map_err(|e| e.to_string())?;
    for relative in ["tools/repo-policy/src/doc_roles.rs", "Cargo.toml"] {
        let path = fixture.0.join(relative);
        let original = std::fs::read(&path).map_err(|e| e.to_string())?;
        let mut changed = original.clone();
        changed.extend_from_slice(b"\n// wrong-source control\n");
        std::fs::write(&path, changed).map_err(|e| e.to_string())?;
        let refused = fixture.run("check-doc-roles")?;
        assert!(!refused.status.success());
        assert!(refused.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("policy executable is stale or belongs to a different source tree")
        );
        assert_eq!(
            std::fs::read(&report).map_err(|e| e.to_string())?,
            historical_report,
            "a stale executable must not replace the retained historical report"
        );
        std::fs::write(path, original).map_err(|e| e.to_string())?;
    }
    assert!(fixture.run("check-doc-roles")?.status.success());
    Ok(())
}

#[test]
fn positioning_language_frontdoor_reports_the_offending_line() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let allowlist = ".ripr/positioning-language-allowlist.txt";
    copy(
        &test_support::workspace_root()?.join(allowlist),
        &fixture.0.join(allowlist),
    )?;
    let clean = fixture.run("check-positioning-language")?;
    assert_eq!(
        clean.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert_eq!(
        clean.stdout,
        b"check-positioning-language: pass (target/ripr/reports/positioning-language.md)\n"
    );
    let phrase = ["runtime proof", "from ripr"].join(" ");
    std::fs::write(fixture.0.join("guide.md"), format!("# Guide\n{phrase}\n"))
        .map_err(|e| e.to_string())?;
    let refused = fixture.run("check-positioning-language")?;
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let finding = format!("guide.md:2 contains misleading positioning phrase `{phrase}`");
    assert!(String::from_utf8_lossy(&refused.stderr).contains(&finding));
    let report = std::fs::read_to_string(
        fixture
            .0
            .join("target/ripr/reports/positioning-language.md"),
    )
    .map_err(|e| e.to_string())?;
    assert!(report.contains("Status: fail") && report.contains(&finding));

    // The legacy checker considers only paths below its invocation directory.
    let nested = fixture.0.join("copy");
    std::fs::create_dir(&nested).map_err(|e| e.to_string())?;
    let scoped = fixture
        .command("check-positioning-language")?
        .current_dir(&nested)
        .output()
        .map_err(|e| e.to_string())?;
    assert_eq!(scoped.status.code(), Some(0));
    assert_eq!(scoped.stdout, clean.stdout);
    assert!(
        nested
            .join("target/ripr/reports/positioning-language.md")
            .is_file()
    );
    Ok(())
}

#[test]
fn native_preflight_receipt_crosses_independent_directories_without_reexecution()
-> Result<(), String> {
    let producer = Fixture::new()?;
    let consumer = Fixture::new()?;
    let artifact = Fixture(test_support::scratch("policy-receipt-artifact")?);
    assert_ne!(producer.0, consumer.0);
    let relative = "target/ripr/reports/policy-preflight.json";
    let destination = consumer.0.join(relative);
    // A clean consumer cannot inherit producer-local reports.
    assert!(!destination.exists());
    assert!(!consumer.run("verify-preflight")?.status.success());
    let output = producer.run("preflight")?;
    assert!(
        output.status.success(),
        "native producer: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let produced = std::fs::read(producer.0.join(relative)).map_err(|e| e.to_string())?;
    let retained = artifact.0.join("policy-preflight.json");
    copy(&producer.0.join(relative), &retained)?;
    copy(&retained, &destination)?;
    assert_eq!(
        std::fs::read(&destination).map_err(|e| e.to_string())?,
        produced
    );
    let output = consumer.run("verify-preflight")?;
    assert!(
        output.status.success(),
        "independent consumer: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("no duplicate execution"));
    assert!(
        !consumer.0.join("target/ripr/reports/workflows.md").exists(),
        "verification must not run the producer checks"
    );
    for field in ["source", "compiler", "inputs", "checks"] {
        let mut substituted: serde_json::Value =
            serde_json::from_slice(&produced).map_err(|e| e.to_string())?;
        substituted[field] = serde_json::json!("substituted");
        std::fs::write(&destination, substituted.to_string()).map_err(|e| e.to_string())?;
        assert!(
            !consumer.run("verify-preflight")?.status.success(),
            "substituted {field}"
        );
    }
    copy(&retained, &destination)?;
    // Different consumer inputs invalidate genuine, unchanged producer bytes.
    let input = consumer.0.join("AGENTS.md");
    let original = std::fs::read(&input).map_err(|e| e.to_string())?;
    let mut changed = original.clone();
    changed.extend_from_slice(b"\nChanged after native preflight.\n");
    std::fs::write(&input, changed).map_err(|e| e.to_string())?;
    assert!(!consumer.run("verify-preflight")?.status.success());
    std::fs::write(&input, original).map_err(|e| e.to_string())?;
    assert!(consumer.run("verify-preflight")?.status.success());
    std::fs::remove_file(&destination).map_err(|e| e.to_string())?;
    assert!(!consumer.run("verify-preflight")?.status.success());
    Ok(())
}

#[test]
fn lightweight_product_route_parity_preserves_cli_and_provenance() -> Result<(), String> {
    let source = test_support::workspace_root()?;
    let fixture = Fixture::from_paths(
        &source,
        test_support::scratch("product-route-parity-frontdoor")?,
        &["fixtures/product-route-parity"],
    )?;
    std::fs::create_dir(fixture.0.join(".git")).map_err(|e| e.to_string())?;
    let run = |cwd: &Path, args: &[&str]| -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_repo-policy"))
            .current_dir(cwd)
            .arg("check-product-route-parity")
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    };
    let decode = |out: Output| -> Result<serde_json::Value, String> {
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
    };
    let root_report = decode(run(&fixture.0, &["--json"])?)?;
    let read_report = |cwd: &Path| -> Result<serde_json::Value, String> {
        serde_json::from_slice(
            &std::fs::read(cwd.join("target/ripr/reports/product-route-parity.json"))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    };
    assert_eq!(root_report, read_report(&fixture.0)?);
    let subdir = fixture.0.join("nested");
    std::fs::create_dir(&subdir).map_err(|e| e.to_string())?;
    assert_eq!(decode(run(&subdir, &["--json"])?)?, root_report);
    assert_eq!(read_report(&subdir)?, root_report);
    assert_eq!(
        decode(run(
            &subdir,
            &[
                "--corpus",
                "../fixtures/product-route-parity/corpus.json",
                "--json"
            ]
        )?)?,
        root_report
    );
    let human = run(&fixture.0, &[])?;
    assert!(human.status.success());
    assert!(String::from_utf8_lossy(&human.stdout).contains("product route parity:"));
    for args in [
        vec!["--corpus"],
        vec!["--unknown"],
        vec!["--corpus", "missing.json"],
    ] {
        assert!(!run(&fixture.0, &args)?.status.success());
    }
    let corpus_path = fixture.0.join("fixtures/product-route-parity/corpus.json");
    let original = std::fs::read(&corpus_path).map_err(|e| e.to_string())?;
    let original_json: serde_json::Value =
        serde_json::from_slice(&original).map_err(|e| e.to_string())?;
    let selected = [
        "--corpus",
        "fixtures/product-route-parity/corpus.json",
        "--json",
    ];
    let mut distinct = original_json.clone();
    distinct["subjects"][0]["title"] = "independent checkout input".into();
    std::fs::write(&corpus_path, distinct.to_string()).map_err(|e| e.to_string())?;
    let local = decode(run(&fixture.0, &["--json"])?)?;
    assert_eq!(local["subjects"][0]["title"], "independent checkout input");
    assert_eq!(local, read_report(&fixture.0)?);
    assert_eq!(decode(run(&subdir, &["--json"])?)?, local);
    std::fs::write(&corpus_path, b"{").map_err(|e| e.to_string())?;
    assert!(!run(&fixture.0, &selected)?.status.success());
    assert!(
        !run(&fixture.0, &["--json"])?.status.success(),
        "default must read this checkout corpus, not build checkout"
    );
    assert!(
        !run(&subdir, &["--json"])?.status.success(),
        "subdirectory must read nearest checkout corpus"
    );
    for mutation in 0..3 {
        let mut changed = original_json.clone();
        if mutation == 0 {
            changed["subjects"][0]["subject"]["changed_surfaces"] = serde_json::json!(["unknown"]);
        } else if mutation == 1 {
            let expected = changed["subjects"][0]["expect_semantic_parity"]
                .as_bool()
                .ok_or("missing expectation")?;
            changed["subjects"][0]["expect_semantic_parity"] = (!expected).into();
            changed["subjects"][0]["expect_mismatch_owner"] = "not_proven".into();
        } else {
            let subjects = changed["subjects"]
                .as_array_mut()
                .ok_or("missing subjects")?;
            let fork = subjects
                .iter_mut()
                .find(|s| s["public_fork"] == true)
                .ok_or("missing fork")?;
            fork["reusable_runner"] = "contabo-self-hosted".into();
            fork["expect_public_fork_trust"] = false.into();
        }
        std::fs::write(&corpus_path, changed.to_string()).map_err(|e| e.to_string())?;
        assert!(
            !run(&fixture.0, &selected)?.status.success(),
            "mutation {mutation}"
        );
    }
    std::fs::write(&corpus_path, &original).map_err(|e| e.to_string())?;
    let validate = || {
        let mut violations = Vec::new();
        repo_policy::product_route_parity::validate_product_route_parity_fixture_corpus(
            &fixture.0,
            &mut violations,
        );
        violations
    };
    assert!(validate().is_empty());
    let mut drift = original.clone();
    drift.push(b' ');
    std::fs::write(&corpus_path, drift).map_err(|e| e.to_string())?;
    assert!(validate().iter().any(|v| v.contains("digest drifted")));
    std::fs::write(&corpus_path, original).map_err(|e| e.to_string())?;
    let provenance = fixture
        .0
        .join("fixtures/product-route-parity/provenance.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&provenance).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    manifest["files"] = serde_json::json!([]);
    std::fs::write(&provenance, manifest.to_string()).map_err(|e| e.to_string())?;
    assert!(validate().iter().any(|v| v.contains("must bind")));
    // A nearer checkout with no corpus must not borrow the parent's corpus.
    std::fs::create_dir(subdir.join(".git")).map_err(|e| e.to_string())?;
    assert!(!run(&subdir, &["--json"])?.status.success());
    assert!(
        run(
            &subdir,
            &[
                "--corpus",
                "../fixtures/product-route-parity/corpus.json",
                "--json"
            ]
        )?
        .status
        .success()
    );

    Ok(())
}

// These are the Bash/Python commands of the Linux workflow, not a portable Rust substitute.
#[cfg(unix)]
#[test]
fn base_recovery_rejects_unrelated_git_state() -> Result<(), String> {
    let root = test_support::workspace_root()?;
    let scratch = test_support::scratch("base-recovery-native")?.join("controls");
    let output = Command::new("python3")
        .arg(root.join("tools/repo-policy/tests/base_recovery.py"))
        .arg(scratch)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "native recovery controls failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}
