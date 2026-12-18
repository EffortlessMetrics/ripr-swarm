//! #13185: explicit `--suppression-policy` on `ripr check --format agent` from a
//! foreign cwd through the real CLI.

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use std::path::PathBuf;
use std::process::Command;

const SOURCE: &str = r#"pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}
"#;

struct Fixture {
    _home: PathBuf,
    root: PathBuf,
    decoy: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let home =
            std::env::temp_dir().join(format!("ripr-agent-policy-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&home).map_err(|error| error.to_string())?;
        let fixture = Self {
            root: home.join("repo with spaces"),
            decoy: home.join("foreign cwd"),
            _home: home,
        };
        std::fs::create_dir_all(fixture.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(fixture.root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&fixture.decoy).map_err(|e| e.to_string())?;
        fixture.write(
            "Cargo.toml",
            "[package]\nname = \"agent_policy_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )?;
        fixture.write(".gitignore", "/target/\n")?;
        fixture.write("src/lib.rs", &SOURCE.replace(">=", ">"))?;
        fixture_git_ok(&fixture.root, &["init", "-b", "main"])?;
        fixture_git_ok(&fixture.root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(&fixture.root, &["add", "."])?;
        fixture_git_ok(
            &fixture.root,
            &[
                "-c",
                "user.name=RIPR test",
                "-c",
                "user.email=ripr@example.invalid",
                "commit",
                "--no-gpg-sign",
                "-qm",
                "base",
            ],
        )?;
        fixture.write("src/lib.rs", SOURCE)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn check(&self, extra: &[&str]) -> Result<(i32, String), String> {
        let root = self.root.to_string_lossy();
        let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
        command
            .current_dir(&self.decoy)
            .args([
                "check",
                "--root",
                root.as_ref(),
                "--base",
                "HEAD",
                "--worktree",
                "--quiet",
                "--timeout",
                "60",
                "--format",
                "agent",
            ])
            .args(extra);
        let output = command.output().map_err(|error| error.to_string())?;
        let code = output.status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        Ok((code, stdout))
    }
}

#[test]
fn agent_cli_without_policy_omits_policy_lines() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let (code, stdout) = fixture.check(&[])?;
    if code != 0 {
        return Err(format!("expected success, got {code}\n{stdout}"));
    }
    if stdout.contains("\npolicy=") {
        return Err(format!("no-policy run must not disclose policy:\n{stdout}"));
    }
    Ok(())
}

#[test]
fn agent_cli_applies_explicit_empty_policy_from_foreign_cwd() -> Result<(), String> {
    let fixture = Fixture::new()?;
    fixture.write(
        ".ripr/suppressions.toml",
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"missing/**\"\nreason = \"fixture orphan\"\nowner = \"agent-policy-cli\"\n",
    )?;
    let (code, stdout) = fixture.check(&["--suppression-policy", ".ripr/suppressions.toml"])?;
    if code != 0 {
        return Err(format!("expected success, got {code}\n{stdout}"));
    }
    if !stdout.contains("\npolicy=.ripr/suppressions.toml|") || !stdout.contains("|suppressed=0") {
        return Err(format!("empty policy must still disclose:\n{stdout}"));
    }
    if !stdout.contains("policy_warning=") {
        return Err(format!("unmatched selector must warn:\n{stdout}"));
    }
    Ok(())
}

#[test]
fn agent_cli_refuses_missing_policy_without_success_output() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let (code, stdout) = fixture.check(&["--suppression-policy", "missing-policy.toml"])?;
    if code == 0 || stdout.contains("#ripr agent static-advisory base=") {
        return Err(format!(
            "missing policy must fail closed (code={code}):\n{stdout}"
        ));
    }
    Ok(())
}
