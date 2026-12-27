//! #18667: `ripr review-comments` reads `--base` and `--head` once.
//!
//! The run used to resolve the two revisions again for the diff and again
//! when it bound the workspace canonical delta. A `--head` branch that moved
//! during the run then gave a receipt for the old commit, a diff of the new
//! one, and causal fields from a delta recorded for the new one.
//!
//! The fixture moves the branch from inside the run: a `git` wrapper placed
//! first on `PATH` forwards every call to the real Git, and moves the branch
//! right after the run's first probe of it. Everything the run does after
//! that probe must still describe the commit the probe returned.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const HEAD_BRANCH: &str = "topic";
const BASE_BRANCH: &str = "main";

/// Forwards to the real Git, logs each call, and moves the head branch once,
/// right after the first call that asks which commit it names.
const GIT_WRAPPER: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$RIPR_TEST_GIT_LOG"
PATH="$RIPR_TEST_REAL_PATH" git "$@"
status=$?
case "$*" in
  *"topic^{commit}"*)
    if [ ! -e "$RIPR_TEST_MOVED_MARK" ]; then
      : > "$RIPR_TEST_MOVED_MARK"
      PATH="$RIPR_TEST_REAL_PATH" git -C "$RIPR_TEST_REPO" update-ref \
        refs/heads/topic "$RIPR_TEST_MOVED_HEAD" || exit 97
      printf '%s\n' "MOVED" >> "$RIPR_TEST_GIT_LOG"
    fi
    ;;
esac
exit $status
"#;

struct Fixture {
    scratch: PathBuf,
    repo: PathBuf,
    base: String,
    first_head: String,
    moved_head: String,
}

impl Fixture {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let scratch = std::env::temp_dir().join(format!(
            "ripr-pinned-revisions-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = scratch.join("repo");
        std::fs::create_dir_all(repo.join("src")).map_err(|e| e.to_string())?;
        write(&repo, ".gitignore", "/target/\n")?;
        write(
            &repo,
            "Cargo.toml",
            "[package]\nname = \"pinned\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write(&repo, "src/lib.rs", &lib_source(">="))?;
        git(
            &repo,
            &["-c", "init.templateDir=", "init", "-q", "-b", BASE_BRANCH],
        )?;
        git(&repo, &["config", "user.email", "t@example.com"])?;
        git(&repo, &["config", "user.name", "t"])?;
        git(&repo, &["config", "commit.gpgSign", "false"])?;
        git(&repo, &["add", "-A"])?;
        git(&repo, &["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        let base = git_stdout(&repo, &["rev-parse", "HEAD"])?;

        git(&repo, &["checkout", "-q", "-b", HEAD_BRANCH])?;
        write(&repo, "src/lib.rs", &lib_source(">"))?;
        git(
            &repo,
            &["commit", "-q", "--no-gpg-sign", "-am", "first head"],
        )?;
        let first_head = git_stdout(&repo, &["rev-parse", "HEAD"])?;

        write(
            &repo,
            "src/later.rs",
            "pub fn later_only(amount: i32) -> i32 {\n    if amount > 3 { amount + 7 } else { amount }\n}\n",
        )?;
        git(&repo, &["add", "-A"])?;
        git(
            &repo,
            &["commit", "-q", "--no-gpg-sign", "-m", "moved head"],
        )?;
        let moved_head = git_stdout(&repo, &["rev-parse", "HEAD"])?;

        // The checkout stays on the first head, detached, so moving the
        // branch changes no file the run reads.
        git(&repo, &["checkout", "-q", "--detach", &first_head])?;
        git(&repo, &["update-ref", "refs/heads/topic", &first_head])?;
        Ok(Self {
            scratch,
            repo,
            base,
            first_head,
            moved_head,
        })
    }

    /// A well-formed canonical delta that records `head` as its head commit.
    fn plant_delta_for(&self, head: &str) -> Result<(), String> {
        let dir = self.repo.join("target/ripr/pr");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let delta = serde_json::json!({
            "schema_version": "0.1",
            "base": {"revision": BASE_BRANCH, "commit": self.base, "available": true},
            "head": {"revision": HEAD_BRANCH, "commit": head, "available": true},
            "coverage": {
                "base_items": 0,
                "head_items": 0,
                "matched_items": 0,
                "ambiguous_items": 0,
                "unknown_items": 0,
                "complete": true
            },
            "deltas": []
        });
        std::fs::write(dir.join("canonical-delta.json"), delta.to_string())
            .map_err(|e| e.to_string())
    }

    /// Runs `review-comments --base main --head topic`. With `move_head`, the
    /// branch moves to the later commit after the run's first probe of it.
    fn review_comments(&self, name: &str, move_head: bool) -> Result<Run, String> {
        let bin = self.scratch.join(format!("bin-{name}"));
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let wrapper = bin.join("git");
        std::fs::write(&wrapper, GIT_WRAPPER).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        let log = self.scratch.join(format!("git-{name}.log"));
        let mark = self.scratch.join(format!("moved-{name}.mark"));
        if !move_head {
            // The wrapper moves the branch only while the mark is absent.
            std::fs::write(&mark, "").map_err(|e| e.to_string())?;
        }
        let real_path = std::env::var("PATH").map_err(|e| e.to_string())?;
        let out = self
            .repo
            .join(format!("target/ripr/review-{name}/comments.json"));
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.repo)
            .env("PATH", format!("{}:{real_path}", bin.display()))
            .env("RIPR_TEST_REAL_PATH", &real_path)
            .env("RIPR_TEST_GIT_LOG", &log)
            .env("RIPR_TEST_MOVED_MARK", &mark)
            .env("RIPR_TEST_REPO", &self.repo)
            .env("RIPR_TEST_MOVED_HEAD", &self.moved_head)
            .args(["review-comments", "--root", ".", "--base", BASE_BRANCH])
            .args(["--head", HEAD_BRANCH, "--out"])
            .arg(&out)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "review-comments must complete: {:?}\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let read_json = |path: &Path| -> Result<serde_json::Value, String> {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("read {}: {e}", path.display()))?;
            serde_json::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
        };
        let git_calls = std::fs::read_to_string(&log)
            .map_err(|e| format!("read git log: {e}"))?
            .lines()
            .map(str::to_string)
            .collect();
        Ok(Run {
            document: read_json(&out)?,
            receipt: read_json(&out.with_file_name("run-receipt.json"))?,
            git_calls,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.scratch);
    }
}

struct Run {
    document: serde_json::Value,
    receipt: serde_json::Value,
    git_calls: Vec<String>,
}

impl Run {
    /// The Git calls made after the branch moved.
    fn calls_after_move(&self) -> Result<&[String], String> {
        let moved = self
            .git_calls
            .iter()
            .position(|call| call == "MOVED")
            .ok_or_else(|| format!("the branch never moved: {:?}", self.git_calls))?;
        self.git_calls
            .get(moved + 1..)
            .ok_or_else(|| "the move marker has no tail".to_string())
    }

    fn warnings(&self) -> String {
        self.document["warnings"].to_string()
    }
}

fn lib_source(comparison: &str) -> String {
    format!(
        "pub fn discounted_total(amount: i32) -> i32 {{\n    if amount {comparison} 10 {{ amount - 1 }} else {{ amount }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn above_threshold_gets_discount() {{\n        assert_eq!(discounted_total(11), 10);\n    }}\n}}\n"
    )
}

fn write(repo: &Path, name: &str, text: &str) -> Result<(), String> {
    std::fs::write(repo.join(name), text).map_err(|e| e.to_string())
}

fn git(repo: &Path, args: &[&str]) -> Result<(), String> {
    git_stdout(repo, args).map(|_stdout| ())
}

fn git_stdout(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The fixture is real: three distinct commits, and a delta recorded for the
/// head the run names is applied when the branch does not move. Without this
/// the "ignored" assertions below could pass because no delta is ever read.
#[test]
fn a_delta_recorded_for_the_unmoved_head_is_applied() -> Result<(), String> {
    let fixture = Fixture::create()?;
    assert_ne!(fixture.base, fixture.first_head);
    assert_ne!(fixture.first_head, fixture.moved_head);
    fixture.plant_delta_for(&fixture.first_head)?;

    let run = fixture.review_comments("steady", false)?;

    assert_eq!(run.receipt["head_sha"], fixture.first_head.as_str());
    assert_eq!(
        run.document["causal_comparison"]["available"], true,
        "{}",
        run.document
    );
    assert!(!run.warnings().contains("ignored"), "{}", run.warnings());
    assert!(
        !run.git_calls.iter().any(|call| call == "MOVED"),
        "the branch must not move in this run: {:?}",
        run.git_calls
    );
    Ok(())
}

/// The branch moves after the run's first probe of it. The receipt, the diff
/// and the delta binding must all still name the commit that probe returned.
#[test]
fn head_moved_during_the_run_keeps_every_stage_on_the_first_commit() -> Result<(), String> {
    let fixture = Fixture::create()?;
    // Recorded for the commit the branch moves to: a run that resolved
    // `--head` again at render time would accept it.
    fixture.plant_delta_for(&fixture.moved_head)?;

    let run = fixture.review_comments("moved", true)?;

    // The branch really moved, and it moved during the run.
    assert_eq!(
        git_stdout(&fixture.repo, &["rev-parse", "refs/heads/topic"])?,
        fixture.moved_head
    );
    let after_move = run.calls_after_move()?;
    assert!(
        !after_move.is_empty(),
        "the run must keep working after the move: {:?}",
        run.git_calls
    );

    // Receipt: the commits the first probes returned.
    assert_eq!(run.receipt["base_sha"], fixture.base.as_str());
    assert_eq!(run.receipt["head_sha"], fixture.first_head.as_str());
    assert_eq!(
        run.document["run_receipt"]["head_sha"],
        fixture.first_head.as_str(),
        "{}",
        run.document
    );

    // Causal subject: the delta recorded for the moved head is ignored, and
    // the notice names both commits.
    assert!(
        run.document.get("causal_comparison").is_none(),
        "a delta recorded for the moved head was applied: {}",
        run.document
    );
    let warnings = run.warnings();
    assert!(
        warnings.contains("canonical delta target/ripr/pr/canonical-delta.json ignored"),
        "{warnings}"
    );
    assert!(
        warnings.contains(&format!("it records head {}", fixture.moved_head)),
        "{warnings}"
    );
    assert!(
        warnings.contains(&format!("this run analyzes head {}", fixture.first_head)),
        "{warnings}"
    );

    // Diff and every later Git call: the pinned commits, never the branch
    // name and never the commit it moved to.
    let pinned_range = format!("{}...{}", fixture.base, fixture.first_head);
    assert!(
        after_move.iter().any(|call| {
            call.split_whitespace().any(|word| word == "diff") && call.contains(&pinned_range)
        }),
        "the range diff must run after the move and name the pinned commits: {after_move:?}"
    );
    for call in after_move {
        assert!(
            !call.contains(HEAD_BRANCH) && !call.contains(&fixture.moved_head),
            "a Git call after the move reads the moved head: {call}"
        );
    }
    // The later commit added `src/later.rs`; the first head has no such file.
    assert!(
        !run.document.to_string().contains("later"),
        "the guidance describes the moved head: {}",
        run.document
    );
    Ok(())
}

/// The diff loader reads commit ids, but its refusal must name `--base` and
/// `--head` as they were typed: nobody recognizes an id they did not write.
#[test]
fn unrelated_histories_are_refused_under_the_names_as_given() -> Result<(), String> {
    let fixture = Fixture::create()?;
    git(&fixture.repo, &["checkout", "-q", "--orphan", "island"])?;
    git(
        &fixture.repo,
        &["commit", "-q", "--no-gpg-sign", "-m", "unrelated root"],
    )?;
    let island = git_stdout(&fixture.repo, &["rev-parse", "HEAD"])?;

    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&fixture.repo)
        .args(["review-comments", "--root", ".", "--base", BASE_BRANCH])
        .args(["--head", "island"])
        .output()
        .map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    let receipt = std::fs::read_to_string(fixture.repo.join("target/ripr/review/run-receipt.json"))
        .map_err(|e| format!("read run receipt: {e}"))?;
    let document: serde_json::Value =
        serde_json::from_str(&receipt).map_err(|e| format!("parse run receipt: {e}"))?;
    // The receipt still records the commits; only the message uses names.
    assert_eq!(document["base_sha"], fixture.base.as_str(), "{receipt}");
    assert_eq!(document["head_sha"], island.as_str(), "{receipt}");
    assert!(
        stderr.contains("for a ref on `island`'s history"),
        "{stderr}"
    );
    assert!(stderr.contains(&format!("`{BASE_BRANCH}`")), "{stderr}");
    for id in [&fixture.base, &island] {
        assert!(!stderr.contains(id.as_str()), "names the id {id}: {stderr}");
    }
    Ok(())
}
