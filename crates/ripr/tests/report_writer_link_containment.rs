//! `receipt write` and `feedback record` write under `target/ripr/{receipts,
//! feedback}`, never the cache, so an explicit `RIPR_CACHE_DIR` must not waive
//! the escaping-link check, and `receipt write` must be guarded without
//! `--root` (#11477). `pilot`'s default report directory `target/ripr/pilot`
//! follows the same rule (#9365).

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    victim: PathBuf,
    cache: PathBuf,
}

impl Fixture {
    fn new(label: &str, linked_child: &str) -> Result<Self, String> {
        Self::linking(label, Some(&format!("target/ripr/{linked_child}")))
    }

    /// A workspace whose `link` (root-relative), when given, is a symlink to
    /// the empty `victim` directory outside it.
    fn linking(label: &str, link: Option<&str>) -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-link-containment-{label}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let victim = base.join("victim");
        let cache = base.join("cache");
        fs::create_dir_all(&repo).map_err(|e| e.to_string())?;
        fs::create_dir_all(&victim).map_err(|e| e.to_string())?;
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        // Without `--root`, the command resolves the workspace root by walking
        // up from the current directory, as `ripr check` does (#17768). Make
        // the fixture its own workspace so that walk stops here and never
        // reaches an enclosing checkout (TMPDIR may sit inside one).
        fs::write(repo.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|e| e.to_string())?;
        if let Some(link) = link {
            let link = repo.join(link);
            if let Some(parent) = link.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::os::unix::fs::symlink(&victim, link).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            base,
            repo,
            victim,
            cache,
        })
    }

    fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
        self.run_in(&self.repo, args)
    }

    fn run_in(&self, cwd: &std::path::Path, args: &[&str]) -> Result<std::process::Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .current_dir(cwd)
            .env("RIPR_CACHE_DIR", &self.cache)
            // A fixture without `.git` is outside Git, wherever TMPDIR sits.
            .env("GIT_CEILING_DIRECTORIES", &self.base)
            .output()
            .map_err(|e| format!("run ripr {args:?}: {e}"))
    }

    fn assert_refused_and_untouched(&self, output: &std::process::Output) -> Result<(), String> {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !stderr.contains("resolves outside the workspace") {
            return Err(format!(
                "expected escaping-link refusal, got {:?}: {stderr}",
                output.status
            ));
        }
        let leaked = count_files(&self.victim);
        if leaked != 0 {
            return Err(format!("{leaked} file(s) written through the link"));
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    let path = entry.path();
                    if path.is_dir() { count_files(&path) } else { 1 }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[test]
fn receipt_write_refuses_escaping_receipts_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("receipt", "receipts")?;
    let output = fixture.run(&[
        "receipt",
        "write",
        "--gap",
        "g",
        "--verify-command",
        "c",
        "--status",
        "passed",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}

#[test]
fn feedback_record_refuses_escaping_feedback_link_even_with_cache_dir_set() -> Result<(), String> {
    let fixture = Fixture::new("feedback", "feedback")?;
    let output = fixture.run(&[
        "feedback",
        "record",
        "--snapshot",
        "snap",
        "--reason",
        "useful_actionable",
        "--root",
        ".",
    ])?;
    fixture.assert_refused_and_untouched(&output)
}

#[cfg(feature = "lang-rust")]
/// A one-function package, so `pilot` has something to inventory.
fn pilot_fixture(label: &str, link: Option<&str>) -> Result<Fixture, String> {
    let fixture = Fixture::linking(label, link)?;
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    fs::create_dir_all(fixture.repo.join("src")).map_err(|e| e.to_string())?;
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn over(n: u32) -> bool {\n    n > 10\n}\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(fixture)
}

/// A link below the report directory, and other spellings of that directory,
/// are judged like the default one.
#[cfg(feature = "lang-rust")]
#[test]
fn pilot_out_refuses_nested_links_and_other_spellings() -> Result<(), String> {
    let nested = "target/ripr/pilot/nested";
    for (label, link, cwd, root, out) in [
        ("nested", nested, "repo", None, nested),
        (
            "nested-deeper",
            nested,
            "repo",
            None,
            "target/ripr/pilot/nested/a/b",
        ),
        (
            "member",
            "target",
            "repo/crates/a",
            None,
            "../../target/ripr/pilot",
        ),
        (
            "member-root",
            "target",
            "repo/crates/a",
            Some("../.."),
            "../../target/ripr/pilot",
        ),
        (
            "sibling",
            "target",
            "repo",
            Some("."),
            "../repo/target/ripr/pilot",
        ),
        (
            "alias-out",
            "target",
            "repo",
            None,
            "alias/target/ripr/pilot",
        ),
        (
            "alias-root",
            "target",
            "repo",
            Some("alias"),
            "target/ripr/pilot",
        ),
        (
            "dot-dot",
            nested,
            "repo",
            None,
            "target/ripr/pilot/new/../nested",
        ),
        (
            "dot-dot-target",
            "target",
            "repo",
            None,
            "target/../target/ripr/pilot",
        ),
    ] {
        let fixture = pilot_fixture(label, Some(link))?;
        fs::create_dir_all(fixture.repo.join("crates/a")).map_err(|e| e.to_string())?;
        let alias = fixture.base.join("alias");
        std::os::unix::fs::symlink(&fixture.repo, &alias).map_err(|e| e.to_string())?;
        let spelled = |value: &str| match value.strip_prefix("alias") {
            Some(rest) => format!("{}{rest}", alias.display()),
            None => value.to_string(),
        };
        let out = spelled(out);
        let root = root.map(spelled);
        let mut args = vec!["pilot", "--out", &out];
        if let Some(root) = &root {
            args.extend_from_slice(&["--root", root]);
        }
        let output = fixture.run_in(&fixture.base.join(cwd), &args)?;
        if label == "dot-dot" {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if output.status.success()
                || !stderr.contains("contains a `..` component")
                || count_files(&fixture.victim) != 0
            {
                return Err(format!(
                    "{label}: expected a `..` refusal, got {:?}: {stderr}",
                    output.status
                ));
            }
        } else {
            fixture
                .assert_refused_and_untouched(&output)
                .map_err(|e| format!("{label}: {e}"))?;
        }
        let resolved = fixture.repo.canonicalize().map_err(|e| e.to_string())?;
        let next_step = format!(
            "RIPR_CACHE_DIR=/var/cache/ripr ripr pilot --root {} --out /tmp/ripr-pilot",
            resolved.display()
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains(&next_step) {
            return Err(format!("{label}: unexpected next step: {stderr}"));
        }
    }
    Ok(())
}

/// Controls for the refusals above: with nothing linked out, a nested report
/// directory and another spelling of it are written.
#[cfg(feature = "lang-rust")]
#[test]
fn pilot_out_writes_nested_and_respelled_directories_without_links() -> Result<(), String> {
    for (label, cwd, out) in [
        ("ok-nested", "repo", "target/ripr/pilot/nested"),
        (
            "ok-member",
            "repo/crates/a",
            "../../target/ripr/pilot/nested",
        ),
    ] {
        let fixture = pilot_fixture(label, None)?;
        let cwd = fixture.base.join(cwd);
        fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
        let output = fixture.run_in(&cwd, &["pilot", "--out", out])?;
        if !output.status.success() || !cwd.join(out).join("pilot-summary.json").is_file() {
            return Err(format!(
                "{label}: expected a written summary, got {:?}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn pilot_default_out_refuses_escaping_parents_even_with_cache_dir_set() -> Result<(), String> {
    for (label, link) in [
        ("pilot-target", "target"),
        ("pilot-ripr", "target/ripr"),
        ("pilot-out", "target/ripr/pilot"),
    ] {
        for root_args in [&[][..], &["--root", "."][..]] {
            let fixture = pilot_fixture(label, Some(link))?;
            let mut args = vec!["pilot"];
            args.extend_from_slice(root_args);
            let output = fixture.run(&args)?;
            fixture
                .assert_refused_and_untouched(&output)
                .map_err(|e| format!("{link} {root_args:?}: {e}"))?;
        }
    }
    Ok(())
}

/// Every refusal names a next step that `pilot` itself accepts: both outputs
/// moved. `RIPR_CACHE_DIR` alone would only reach the report refusal.
#[cfg(feature = "lang-rust")]
#[test]
fn pilot_refusal_next_step_runs_and_printed_pilot_command_is_guarded() -> Result<(), String> {
    let fixture = pilot_fixture("pilot-next-step", Some("target"))?;
    let repo = fixture.repo.to_string_lossy().into_owned();
    let out = fixture.repo.join("target/ripr/pilot");
    let out = out.to_string_lossy().into_owned();

    // The command `agent status` and `first-pr` print, replayed as printed.
    let printed = fixture.run(&["pilot", "--root", &repo, "--out", &out])?;
    fixture.assert_refused_and_untouched(&printed)?;

    let next_step = "replace it with a real directory, or move both outputs by adding \
         RIPR_CACHE_DIR and an --out outside target/ to the command, for example: \
         RIPR_CACHE_DIR=/var/cache/ripr ripr pilot --root ";
    let stderr = String::from_utf8_lossy(&printed.stderr);
    if !stderr.contains(next_step) {
        return Err(format!("unexpected next step: {stderr}"));
    }

    let elsewhere = fixture.base.join("reports");
    let followed = fixture.run(&["pilot", "--out", &elsewhere.to_string_lossy()])?;
    if !followed.status.success() || !elsewhere.join("pilot-summary.json").is_file() {
        return Err(format!(
            "the advised form must run, got {:?}: {}",
            followed.status,
            String::from_utf8_lossy(&followed.stderr)
        ));
    }
    match count_files(&fixture.victim) {
        0 => Ok(()),
        leaked => Err(format!("{leaked} file(s) written through the link")),
    }
}

/// Doctor must not send a user to a `pilot` that would refuse (#9365). Outside
/// Git, and with an unborn `HEAD`, it normally recommends whole-repository pilot.
#[cfg(feature = "lang-rust")]
#[test]
fn doctor_does_not_recommend_pilot_where_its_reports_are_refused() -> Result<(), String> {
    for (label, link, unborn, refused) in [
        ("doctor-linked", Some("target/ripr/pilot"), false, true),
        ("doctor-plain", None, false, false),
        (
            "doctor-unborn-linked",
            Some("target/ripr/pilot"),
            true,
            true,
        ),
        ("doctor-unborn-plain", None, true, false),
    ] {
        let fixture = pilot_fixture(label, link)?;
        if unborn {
            // The smallest directory Git reads as a repository with no commit.
            for dir in [".git/objects", ".git/refs/heads"] {
                fs::create_dir_all(fixture.repo.join(dir)).map_err(|e| e.to_string())?;
            }
            fs::write(fixture.repo.join(".git/HEAD"), "ref: refs/heads/main\n")
                .map_err(|e| e.to_string())?;
        }
        let output = fixture.run(&["doctor", "--root", "."])?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        // Outside Git with pilot refused there is no command to run, so no
        // screen may tell the user to run one.
        if refused && !unborn {
            let verbose = fixture.run(&["doctor", "--root", ".", "--verbose"])?;
            let verbose = String::from_utf8_lossy(&verbose.stdout);
            let line = "- Safe next action: fix the `ripr pilot` report location (see below) to explore without Git history, or fix the Git check";
            for screen in [&stdout, &verbose] {
                if !screen.contains(line) || screen.contains("run the recommended first command") {
                    return Err(format!("{label}: {screen}"));
                }
            }
            let json = fixture.run(&["doctor", "--root", ".", "--json"])?;
            let json: serde_json::Value =
                serde_json::from_slice(&json.stdout).map_err(|e| e.to_string())?;
            let stop = &json["canonical_next_action"]["stop"];
            if stop["kind"] != "doctor_recovery" || stop["check_name"] != "pilot_output_location" {
                return Err(format!("{label}: unexpected canonical stop: {stop}"));
            }
        }
        // The refusal's own relocation example is not an offer.
        let offers_pilot = stdout
            .lines()
            .any(|line| line.contains("ripr pilot --root") && !line.contains("RIPR_CACHE_DIR="));
        let advises = stdout.contains("`ripr pilot` refuses its default report directory here");
        if offers_pilot == refused || advises != refused {
            return Err(format!("{label}: {stdout}"));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn pilot_with_cache_dir_set_writes_reports_when_no_report_path_is_linked() -> Result<(), String> {
    // A plain `target`, and an explicit `--out` elsewhere while `target` is
    // linked: the variable still waives the cache check for the latter.
    for (label, link, out) in [
        ("pilot-plain", None, None),
        ("pilot-explicit-out", Some("target"), Some("reports")),
    ] {
        let fixture = pilot_fixture(label, link)?;
        let mut args = vec!["pilot"];
        if let Some(out) = out {
            args.extend_from_slice(&["--out", out]);
        }
        let output = fixture.run(&args)?;
        let summary = fixture
            .repo
            .join(out.unwrap_or("target/ripr/pilot"))
            .join("pilot-summary.json");
        if !output.status.success() || !summary.is_file() {
            return Err(format!(
                "{label}: expected a written summary, got {:?}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let leaked = count_files(&fixture.victim);
        if leaked != 0 {
            return Err(format!(
                "{label}: {leaked} file(s) written through the link"
            ));
        }
    }
    Ok(())
}
