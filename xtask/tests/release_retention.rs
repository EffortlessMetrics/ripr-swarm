//! Drive the same checker an operator runs, with isolated observations and history.
#[path = "../../crates/ripr/tests/common/fixture_git.rs"]
mod fixture_git;
#[path = "common/xtask_bin.rs"]
mod xtask_bin;
use fixture_git::{fixture_git_ok as git, fixture_git_output};

use std::{fs, path::Path, time::SystemTime};

const CHECKLIST: &str = "docs/releases/0.11.0-cut-checklist.md";
// Actual unchecked row immediately before #16434.
const HISTORICAL: &str = r#"- [ ] Retain PR #3529 as historical do-not-merge evidence until the accepted
      successor transaction explicitly consumes or supersedes it.
      [PR #3529](https://github.com/EffortlessMetrics/ripr-swarm/pull/3529) is
      closed unmerged; its [closure comment](https://github.com/EffortlessMetrics/ripr-swarm/pull/3529#issuecomment-5883092232) asserts supersession
      without identifying an accepted successor that explicitly disposes of the
      packet. Closure alone does not discharge this obligation. Preserve its
      branch and evidence pending that disposition. Record a link here to the
      accepted successor's explicit consumption or supersession naming #3529,
      together with the packet's frozen W7
      `83217e97ec6847db41d757f57279a8b1ca433fe6`, before checking this row or
      deleting the branch. A resolvable successor and shared ancestry alone are
      insufficient.
"#;
const ACCEPTED: &str = "- [x] Retain PR #3529 as historical do-not-merge evidence until the accepted
      successor transaction explicitly consumes or supersedes it.
      [PR #3529](https://github.com/EffortlessMetrics/ripr-swarm/pull/3529) is explicitly superseded
      for 0.11.0 release purposes by the [replacement transaction](https://github.com/EffortlessMetrics/ripr/issues/1768).
";
const CLOSED: &str = r#"{"number":3529,"state":"CLOSED","url":"https://github.com/EffortlessMetrics/ripr-swarm/pull/3529"}"#;

fn check(
    root: &Path,
    extra: &[&str],
    success: bool,
    message: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let output = xtask_bin::output(|cmd| {
        cmd.current_dir(root)
            .args(["check-release-targets", "--retention-pr", "pr.json"])
            .args(extra);
    })?;
    let diagnostic = format!(
        "{}{}",
        String::from_utf8(output.stdout)?,
        String::from_utf8(output.stderr)?
    );
    assert_eq!(output.status.success(), success, "{diagnostic}");
    assert!(diagnostic.contains(message), "{diagnostic}");
    Ok(())
}

#[test]
fn compares_one_declared_retention_obligation() -> Result<(), Box<dyn std::error::Error>> {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("retention-{}-{nonce}", std::process::id()));
    fs::create_dir_all(root.join("docs/releases"))?;
    let observation = root.join("pr.json");
    let checklist = root.join(CHECKLIST);
    fs::write(&checklist, HISTORICAL)?;
    check(&root, &[], false, "PR observation pr.json")?;
    fs::write(&observation, CLOSED)?;
    fs::write(
        &checklist,
        format!("````md\n{HISTORICAL}````\n<!--\n{HISTORICAL}-->\n"),
    )?;
    check(&root, &[], false, "no matching retention declaration")?;
    fs::write(&checklist, format!("{HISTORICAL}{HISTORICAL}"))?;
    check(&root, &[], false, "ambiguous retention rows")?;
    fs::write(&checklist, HISTORICAL)?;

    check(&root, &[], false, "PR #3529 observed closed while")?;
    fs::write(&observation, CLOSED.replace("CLOSED", "MERGED"))?;
    check(&root, &[], false, "PR #3529 observed closed while")?;
    fs::write(&observation, CLOSED.replace("CLOSED", "OPEN"))?;
    check(&root, &[], true, "PR #3529 observed open")?;
    fs::write(&observation, CLOSED.replace("ripr-swarm", "ripr"))?;
    check(&root, &[], false, "does not bind")?;
    fs::write(&observation, CLOSED.replace("3529", "352"))?;
    check(
        &root,
        &[],
        false,
        "no matching retention declaration for PR #352",
    )?;
    fs::write(&observation, CLOSED)?;

    git(&root, &["init", "--template="])?;
    git(&root, &["config", "user.name", "Release fixture"])?;
    git(&root, &["config", "user.email", "fixture@example.invalid"])?;
    git(&root, &["add", CHECKLIST])?;
    git(&root, &["commit", "-m", "Declare W7 retention"])?;
    fs::write(&checklist, HISTORICAL.replacen("[ ]", "[x]", 1))?;
    git(&root, &["commit", "-am", "Checkbox only"])?;
    let tick = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned();
    git(&root, &["update-ref", "refs/remotes/origin/main", &tick])?;
    check(
        &root,
        &["--accepted-amendment", &tick],
        false,
        "does not bind PR #3529",
    )?;
    fs::write(&checklist, HISTORICAL)?;
    git(
        &root,
        &["commit", "-am", "Retain pending accepted successor"],
    )?;
    let still_pending = HISTORICAL
        .replacen("[ ]", "[x]", 1)
        .replace("is\n      closed unmerged", "is already closed unmerged");
    fs::write(&checklist, still_pending)?;
    git(
        &root,
        &[
            "commit",
            "-am",
            "Correct the closure note without accepting supersession",
        ],
    )?;
    let editorial = fixture_git_output(&root, &["rev-parse", "HEAD"])?;
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", editorial.trim()],
    )?;
    check(
        &root,
        &["--accepted-amendment", editorial.trim()],
        false,
        "does not bind PR #3529",
    )?;
    fs::write(&checklist, HISTORICAL)?;
    git(&root, &["commit", "-am", "Restore outstanding row"])?;
    let conditional = ACCEPTED.trim_end().trim_end_matches('.');
    fs::write(
        &checklist,
        format!("{conditional} only if a future owner accepts it. The decision is outstanding.\n"),
    )?;
    git(
        &root,
        &["commit", "-am", "Describe a conditional future decision"],
    )?;
    let future = fixture_git_output(&root, &["rev-parse", "HEAD"])?;
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", future.trim()],
    )?;
    check(
        &root,
        &["--accepted-amendment", future.trim()],
        false,
        "does not bind PR #3529",
    )?;
    fs::write(&checklist, HISTORICAL)?;
    git(&root, &["commit", "-am", "Keep pending until the decision"])?;
    fs::write(&checklist, ACCEPTED)?;
    git(
        &root,
        &[
            "commit",
            "-am",
            "Explicit supersession for the replacement transaction",
        ],
    )?;
    let accepted = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_owned();
    let receipt = ["--accepted-amendment", &accepted];
    check(
        &root,
        &[],
        false,
        "requires the release owner's accepted amendment",
    )?;
    check(&root, &receipt, false, "cannot verify accepted amendment")?;
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", &accepted],
    )?;
    check(
        &root,
        &receipt,
        true,
        &format!("matches named accepted amendment {accepted}"),
    )?;
    fs::write(
        &checklist,
        ACCEPTED.replace("explicitly superseded", "still retained"),
    )?;
    check(&root, &receipt, false, "does not bind PR #3529")?;
    assert!(!root.join("target/ripr/reports").exists());
    fs::remove_dir_all(root)?;
    Ok(())
}
