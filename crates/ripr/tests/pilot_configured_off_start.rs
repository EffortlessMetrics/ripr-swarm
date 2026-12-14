//! #18941: `ripr pilot` must not print a `ripr agent repair` start that the
//! start refuses because `ripr.toml` turns the gap's class off for agent
//! results. Real-binary test, so it also proves the command hands the loaded
//! configuration to every pilot surface; the unit tests set it by hand.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LIB: &str = include_str!("../../../fixtures/boundary_gap/input/src/lib.rs");
const TEST: &str = include_str!("../../../fixtures/boundary_gap/input/tests/pricing.rs");
const MANIFEST: &str = include_str!("../../../fixtures/boundary_gap/input/Cargo.toml");
const CLASS_OFF: &str = "[severity.seams]\nweakly_gripped = \"off\"\n";
/// The repository-wide value stays on; an override for the gap's file is the
/// cause.
const FILE_OVERRIDE_OFF: &str =
    "[[overrides]]\npath = \"src/**\"\nseverity.seams.weakly_gripped = \"off\"\n";

struct Repo {
    root: PathBuf,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("spawn git {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn write(root: &Path, name: &str, body: &str) -> Result<(), String> {
    std::fs::write(root.join(name), body).map_err(|error| format!("write {name}: {error}"))
}

fn repo(label: &str) -> Result<Repo, String> {
    let root =
        std::env::temp_dir().join(format!("ripr-pilot-18941-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    let repo = Repo { root: root.clone() };
    write(&root, "Cargo.toml", MANIFEST)?;
    write(&root, ".gitignore", "/target/\n")?;
    write(&root, "src/lib.rs", LIB)?;
    write(&root, "tests/pricing.rs", TEST)?;
    git(&root, &["init", "-q"])?;
    git(&root, &["config", "core.autocrlf", "false"])?;
    git(&root, &["branch", "-M", "main"])?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    Ok(repo)
}

struct PilotRun {
    stdout: String,
    md: String,
    summary: Value,
}

fn pilot(root: &Path) -> Result<PilotRun, String> {
    let output = ripr(root, &["pilot"])?;
    let stdout = text(&output.stdout);
    if !output.status.success() {
        return Err(format!("pilot: {stdout}\n{}", text(&output.stderr)));
    }
    let out = root.join("target/ripr/pilot");
    let summary = std::fs::read_to_string(out.join("pilot-summary.json"))
        .map_err(|error| format!("read pilot-summary.json: {error}"))?;
    let md = std::fs::read_to_string(out.join("pilot-summary.md"))
        .map_err(|error| format!("read pilot-summary.md: {error}"))?;
    Ok(PilotRun {
        stdout,
        md,
        summary: serde_json::from_str(&summary).map_err(|error| error.to_string())?,
    })
}

#[test]
fn pilot_offers_no_repair_start_for_a_class_the_configuration_turns_off() -> Result<(), String> {
    offers_no_start_under("class", CLASS_OFF)
}

#[test]
fn pilot_offers_no_repair_start_for_a_file_an_override_turns_off() -> Result<(), String> {
    offers_no_start_under("override", FILE_OVERRIDE_OFF)
}

fn offers_no_start_under(label: &str, config: &str) -> Result<(), String> {
    let repo = repo(label)?;
    let root = repo.root.as_path();

    // Control: without the setting pilot offers the start for the top gap.
    let control = pilot(root)?;
    let top = &control.summary["top_actionable_seams"][0];
    assert_eq!(
        top["grip_class"], "weakly_gripped",
        "the fixture's top gap must be the class the setting turns off: {top:#}"
    );
    assert_eq!(top["repair_eligible"], true, "{top:#}");
    let seam_id = top["seam_id"]
        .as_str()
        .ok_or_else(|| format!("top row has no seam_id: {top:#}"))?
        .to_string();
    let offered = control.summary["next"]["repair_command"]
        .as_str()
        .ok_or_else(|| format!("control offers no start: {:#}", control.summary["next"]))?;
    assert!(
        offered.contains("agent repair") && offered.contains(&seam_id),
        "control start must name the top gap: {offered}"
    );
    assert!(
        control.stdout.contains("--seam-id") && control.md.contains("--seam-id"),
        "control terminal and Markdown must print the start: {}\n{}",
        control.stdout,
        control.md
    );

    write(root, "ripr.toml", config)?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "turn the class off"])?;

    // The start itself refuses the gap under this configuration.
    let start = ripr(
        root,
        &[
            "agent",
            "repair",
            "--seam-id",
            &seam_id,
            "--phase",
            "before",
        ],
    )?;
    let refusal = format!("{}{}", text(&start.stdout), text(&start.stderr));
    assert!(
        !start.status.success() && refusal.contains("configured off"),
        "the start must refuse the gap for its configuration: {refusal}"
    );

    // So pilot offers it on no surface, and says why.
    let off = pilot(root)?;
    let row = off.summary["top_actionable_seams"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["seam_id"] == seam_id.as_str()))
        .ok_or_else(|| format!("the gap must still be listed: {:#}", off.summary))?;
    assert_eq!(row["repair_eligible"], false, "{row:#}");
    assert_eq!(
        row["repair_ineligibility"]["reason"], "configured_off",
        "{row:#}"
    );
    assert!(
        off.summary["next"]["repair_command"].is_null(),
        "no start may be offered: {:#}",
        off.summary["next"]
    );
    for (surface, body) in [("terminal", &off.stdout), ("markdown", &off.md)] {
        // The note names `ripr agent repair` in words; a start is the
        // command with its `--seam-id`.
        assert!(
            !body.contains("--seam-id"),
            "{surface} must not print a repair start: {body}"
        );
        assert!(
            body.contains("[severity.seams]"),
            "{surface} must name the setting: {body}"
        );
    }
    Ok(())
}
