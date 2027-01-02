//! #10702: `ripr check` and `ripr repair` agree on whether a static gap
//! remains, or the check screen prints the one reason they differ.
//!
//! - an `exposed` finding says "nothing to repair here", never "missing
//!   evidence" or "no seam", while repair reports the seam as gripped;
//! - check never says it found no seam in the finding's file when repair
//!   lists seams in that file.

#[path = "common/fixture_temp.rs"]
mod fixture_temp;

use fixture_temp::fixture_temp_dir;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"ar\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

struct Repo(PathBuf);

impl Repo {
    fn create(old_src: &str, new_src: &str, test: &str) -> Result<Self, String> {
        Self::create_with(old_src, new_src, test, true)
    }

    /// The change stays in the working tree, so the diff a bare `ripr check`
    /// reads is available to `ripr repair` too.
    fn create_uncommitted(old_src: &str, new_src: &str, test: &str) -> Result<Self, String> {
        Self::create_with(old_src, new_src, test, false)
    }

    /// A two-package workspace (`wscore` owns `discount`, `app` calls it),
    /// with the change optionally left uncommitted. `files` are
    /// (relative path, text) pairs written before the base commit; the
    /// `wscore/src/lib.rs` text is rewritten to `new_src` afterwards.
    fn create_workspace(
        files: &[(&str, &str)],
        new_src: &str,
        commit_change: bool,
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = fixture_temp_dir().join(format!(
            "ripr-check-repair-agree-ws-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        for (name, text) in files {
            if let Some(parent) = std::path::Path::new(name).parent() {
                std::fs::create_dir_all(repo.0.join(parent)).map_err(|e| e.to_string())?;
            }
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        repo.write("wscore/src/lib.rs", new_src)?;
        if commit_change {
            repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
        }
        Ok(repo)
    }

    fn create_with(
        old_src: &str,
        new_src: &str,
        test: &str,
        commit_change: bool,
    ) -> Result<Self, String> {
        Self::create_with_base_files(old_src, new_src, test, commit_change, &[])
    }

    /// [`Self::create_with`] with extra (relative path, text) files committed
    /// in the base commit alongside `src/lib.rs` and `tests/t.rs`.
    fn create_with_base_files(
        old_src: &str,
        new_src: &str,
        test: &str,
        commit_change: bool,
        base_files: &[(&str, &str)],
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = fixture_temp_dir().join(format!(
            "ripr-check-repair-agree-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        std::fs::create_dir_all(repo.0.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(repo.0.join("tests")).map_err(|e| e.to_string())?;
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", old_src)?;
        repo.write("tests/t.rs", test)?;
        for (name, text) in base_files {
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        repo.write("src/lib.rs", new_src)?;
        if commit_change {
            repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
        }
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    /// The repository root as pilot spells it in a `git -C <root>` step:
    /// canonical, with a Windows verbatim `\\?\` prefix folded and `/`
    /// separators, the shell-friendly spelling `bound_root` prints.
    fn canonical_root(&self) -> Result<String, String> {
        std::fs::canonicalize(&self.0)
            .map(|path| printed_root(&path.to_string_lossy()))
            .map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        self.git_stdout(args).map(|_| ())
    }

    /// A successful git command's stdout.
    fn git_stdout(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        self.ripr_status(args).map(|(_, text)| text)
    }

    fn ripr_status(&self, args: &[&str]) -> Result<(Option<i32>, String), String> {
        self.ripr_status_env(args, &[])
    }

    fn ripr_status_env(
        &self,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Result<(Option<i32>, String), String> {
        let output = self.ripr_output(args, env)?;
        Ok((
            output.status.code(),
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        ))
    }
}

impl Repo {
    /// The built `ripr` run in this repository, stdout and stderr apart.
    fn ripr_output(&self, args: &[&str], env: &[(&str, &str)]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .envs(env.iter().copied())
            .output()
            .map_err(|e| e.to_string())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn exposed_change_says_nothing_to_repair_in_both_commands() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n",
        "pub fn dbl(x: i32) -> i32 {\n    x * 3\n}\n",
        "use ar::dbl;\n\n#[test]\nfn exact() {\n    assert_eq!(dbl(2), 6);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: exposed"),
        "precondition, check reads exposed:\n{check}"
    );
    assert!(
        check.contains("no repair start offered: nothing to repair here")
            && check.contains("already notice this change (exposed)"),
        "check must say there is nothing to repair:\n{check}"
    );
    for leak in [
        "no spot in this finding's file",
        "no repairable spot in this finding's file",
        "no spot in this finding's file",
        "missing",
        "found no seam",
        "found no repairable spot",
    ] {
        let advisory: Vec<&str> = check
            .lines()
            .filter(|line| line.contains("no repair start offered"))
            .collect();
        assert!(
            advisory.iter().all(|line| !line.contains(leak)),
            "an exposed finding must not print {leak:?}: {advisory:?}"
        );
    }
    let repair = repo.ripr(&["repair", "--root", "."])?;
    assert!(
        repair.contains("already check it") && !repair.contains("missing evidence"),
        "repair must agree that no gap remains:\n{repair}"
    );
    Ok(())
}

/// #21212: a called function no test reaches leads the screen, and the
/// repairable weak gap it leads ahead of keeps its repair start: on the screen,
/// in the JSON and for `ripr repair` without an id.
#[test]
fn a_no_path_lead_keeps_the_repair_start_of_the_gap_behind_it() -> Result<(), String> {
    let source = |op: &str| {
        format!(
            "pub fn discount(a: u32) -> u32 {{\n    if a {op} 100 {{ 10 }} else {{ 0 }}\n}}\n\npub fn fee(w: u32) -> u32 {{\n    if w {op} 50 {{ 7 }} else {{ 3 }}\n}}\n\npub fn total(w: u32) -> u32 {{\n    fee(w)\n}}\n"
        )
    };
    let test = "use ar::discount;\n\n#[test]\nfn big() {\n    assert!(discount(200) > 1);\n}\n";
    let possible = "State: a possible test gap (no test path found)";
    let repo = Repo::create(&source(">"), &source(">="), test)?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(check.contains("File: ./src/lib.rs:6"), "{check}");
    assert!(check.contains(possible), "{check}");
    let heading = "\nIf no existing test covers it, start one:\n";
    assert!(check.contains(heading), "{check}");
    assert!(!check.contains("Write a test for it:"), "{check}");
    let command = check
        .split_once("ripr can start a repair for another gap in this change (./src/lib.rs:2):\n  ")
        .and_then(|(_, rest)| rest.lines().next())
        .ok_or_else(|| format!("no start for the other gap: {check}"))?;
    let seam = command
        .strip_prefix("ripr repair ")
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or_else(|| format!("not a repair command: {command}"))?;

    let json = repo.ripr(&["check", "--base", "HEAD~1", "--format", "json"])?;
    let start = json
        .find('{')
        .ok_or_else(|| format!("no JSON document: {json}"))?;
    let document: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
        .into_iter()
        .next()
        .ok_or("empty JSON output")?
        .map_err(|e| format!("{e}: {json}"))?;
    assert_eq!(document["canonical_next_action"]["stop"]["case"], "top_gap");
    // The start sits on the weak gap's own route, never on the lead's.
    let id_of = |class: &str| {
        document["findings"]
            .as_array()
            .and_then(|all| all.iter().find(|row| row["classification"] == class))
            .map(|row| row["id"].clone())
            .ok_or_else(|| format!("no {class} finding: {json}"))
    };
    let gap = id_of("weakly_exposed")?;
    let lead = id_of("no_static_path")?;
    assert_eq!(document["canonical_next_action"]["subject"]["item"], lead);
    let starts: Vec<_> = document["finding_routes"]
        .as_array()
        .ok_or("no finding routes")?
        .iter()
        .filter(|route| route["repair"].is_object())
        .map(|route| (&route["finding_id"], &route["repair"]["seam_id"]))
        .collect();
    assert_eq!(starts, [(&gap, &serde_json::json!(seam))], "{json}");

    let (code, repair) = repo.ripr_status(&["repair", "--base", "HEAD~1"])?;
    assert_eq!(code, Some(0), "{repair}");
    assert!(repair.contains(seam), "{repair}");

    // The lead keeps its own refusal beside that start, and no later line says
    // that ripr has no repair route.
    let unit = |op: &str| {
        format!(
            "pub fn discount(a: u32) -> u32 {{\n    if a {op} 100 {{ 10 }} else {{ 0 }}\n}}\n\npub fn fee(w: &mut Vec<u32>, n: u32) {{\n    if n {op} 50 {{ w.push(n); }}\n}}\n\npub fn total(w: &mut Vec<u32>) {{\n    fee(w, 60)\n}}\n"
        )
    };
    let repo = Repo::create(&unit(">"), &unit(">="), test)?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(check.contains("File: ./src/lib.rs:6"), "{check}");
    assert!(check.contains("no repair start offered: "), "{check}");
    assert!(
        check.contains("ripr can start a repair for another gap in this change (./src/lib.rs:2):\n  ripr repair "),
        "{check}"
    );
    assert!(!check.contains("ripr has no repair route"), "{check}");

    // An uncommitted change names the commit before the start.
    let repo = Repo::create_uncommitted(&source(">"), &source(">="), test)?;
    let check = repo.ripr(&["check", "--worktree"])?;
    let (_, start) = check
        .split_once("ripr can start a repair for another gap in this change (./src/lib.rs:2):\n")
        .ok_or_else(|| format!("no start for the other gap: {check}"))?;
    assert!(
        start.starts_with("  Commit your production change first"),
        "{check}"
    );
    assert!(
        start.contains("  Then start the repair:\n  ripr repair "),
        "{check}"
    );

    // A changed test file ripr could not parse may hold the missing path, so the
    // words stay undecided.
    let broken = "#[test]\nfn other() {\n    assert_eq!(1, 1);\n";
    let repo = Repo::create(&source(">"), &source(">="), test)?;
    repo.write("tests/broken.rs", broken)?;
    repo.git(&["add", "tests/broken.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "--amend", "--no-edit"])?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(check.contains("analysis incomplete"), "{check}");
    assert!(check.contains("File: ./src/lib.rs:6"), "{check}");
    assert!(
        check.contains("State: ripr cannot tell from reading the code"),
        "{check}"
    );
    assert!(!check.contains(possible), "{check}");
    assert!(check.contains(heading), "{check}");
    Ok(())
}

/// #22136: `pilot` prints no repair command that `ripr agent repair` refuses.
/// No test reaches `fee` and `total` calls it, so the start refuses it; the
/// loosely tested `discount` in the same change keeps the lead and its start.
/// A function nothing calls keeps its start too.
#[test]
fn pilot_offers_no_start_that_repair_refuses_for_an_unreached_called_function() -> Result<(), String>
{
    let discount = |op: &str| {
        format!(
            "pub fn discount(a: u32) -> u32 {{\n    if a {op} 100 {{ 10 }} else {{ 0 }}\n}}\n\n"
        )
    };
    let fee = |op: &str| {
        format!("pub fn fee(w: u32) -> u32 {{\n    if w {op} 50 {{ 7 }} else {{ 3 }}\n}}\n")
    };
    let caller = "\npub fn total(w: u32) -> u32 {\n    fee(w)\n}\n";
    let test = "use ar::discount;\n\n#[test]\nfn big() {\n    assert!(discount(200) > 1);\n}\n";
    let note = "`ripr check` does not confirm any test that reaches this changed code, so `ripr agent repair` will not start here";
    let start = |pilot: &str| -> Option<String> {
        pilot
            .lines()
            .find_map(|line| line.trim_start().strip_prefix("repair this gap: ripr "))
            .map(str::to_string)
    };
    let summary = |repo: &Repo| -> Result<serde_json::Value, String> {
        let text = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.json"))
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    };

    // Only `fee` changes: no start, and every surface says why.
    let repo = Repo::create(
        &format!("{}{}{caller}", discount(">"), fee(">")),
        &format!("{}{}{caller}", discount(">"), fee(">=")),
        test,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(pilot.contains("src/lib.rs:6 fee"), "{pilot}");
    assert_eq!(start(&pilot), None, "{pilot}");
    assert!(pilot.contains(note), "{pilot}");
    let json = summary(&repo)?;
    let top = &json["top_actionable_seams"][0];
    assert_eq!(top["repair_eligible"], false, "{top:#}");
    assert_eq!(
        top["repair_ineligibility"]["reason"], "check_finds_no_test_path",
        "{top:#}"
    );
    assert!(json["next"]["repair_command"].is_null(), "{json:#}");
    let seam = top["seam_id"].as_str().ok_or("no seam id")?.to_string();
    let args = [
        "agent",
        "repair",
        "--root",
        ".",
        "--seam-id",
        &seam,
        "--phase",
        "before",
    ];
    let (code, refused) = repo.ripr_status(&args)?;
    assert_ne!(code, Some(0), "the start must refuse: {refused}");
    // The files pilot saves beside the summary carry no such command either.
    for name in ["repo-exposure.json", "agent-seam-packets.json"] {
        let text = std::fs::read_to_string(repo.0.join("target/ripr/pilot").join(name))
            .map_err(|e| e.to_string())?;
        assert!(text.contains(&seam), "{name} lost the gap");
        let command = format!("ripr agent repair --root . --seam-id {seam}");
        assert!(!text.contains(&command), "{name}");
    }
    let md = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.md"))
        .map_err(|e| e.to_string())?;
    assert!(
        md.contains(note) && !md.contains(&format!("--seam-id {seam}")),
        "{md}"
    );

    // Both change: the gap whose start works leads.
    let repo = Repo::create(
        &format!("{}{}{caller}", discount(">"), fee(">")),
        &format!("{}{}{caller}", discount(">="), fee(">=")),
        test,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(pilot.contains("src/lib.rs:2 discount"), "{pilot}");
    let command = start(&pilot).ok_or_else(|| format!("no start: {pilot}"))?;
    let args: Vec<&str> = command.split_whitespace().collect();
    let (code, started) = repo.ripr_status(&args)?;
    assert_eq!(code, Some(0), "{started}");

    // The veto, not the class or the line, decides the order: both gaps are
    // unreached, and the refused `fee` comes first in the file.
    let solo = |op: &str| {
        format!("\npub fn solo(z: u32) -> u32 {{\n    if z {op} 9 {{ 5 }} else {{ 4 }}\n}}\n")
    };
    let repo = Repo::create(
        &format!("{}{caller}{}", fee(">"), solo(">")),
        &format!("{}{caller}{}", fee(">="), solo(">=")),
        "#[test]\nfn other() {}\n",
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    let command = start(&pilot).ok_or_else(|| format!("no start: {pilot}"))?;
    let args: Vec<&str> = command.split_whitespace().collect();
    let (code, started) = repo.ripr_status(&args)?;
    assert_eq!(code, Some(0), "{started}");
    let json = summary(&repo)?;
    let rows = json["top_actionable_seams"].as_array().ok_or("no rows")?;
    let order: Vec<_> = rows
        .iter()
        .take(2) // The unchanged call in `total` follows.
        .map(|row| (row["line"].as_u64(), row["repair_eligible"].as_bool()))
        .collect();
    assert_eq!(
        order,
        [(Some(10), Some(true)), (Some(2), Some(false))],
        "{json:#}"
    );

    // Nothing calls `fee`: the start works and stays.
    let repo = Repo::create(
        &format!("{}{}", discount(">"), fee(">")),
        &format!("{}{}", discount(">"), fee(">=")),
        test,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    let command = start(&pilot).ok_or_else(|| format!("no start: {pilot}"))?;
    let args: Vec<&str> = command.split_whitespace().collect();
    let (code, started) = repo.ripr_status(&args)?;
    assert_eq!(code, Some(0), "{started}");
    Ok(())
}

fn canonical_repair_command_at_line(
    document: &serde_json::Value,
    list: &str,
    line: u64,
) -> Result<Option<String>, String> {
    let items = document[list]
        .as_array()
        .ok_or_else(|| format!("{list} must be an array"))?;
    for item in items {
        if item["line"].as_u64() == Some(line) {
            return Ok(item["evidence_record"]["canonical_item"]["repair_command"]
                .as_str()
                .map(str::to_string));
        }
    }
    Ok(None)
}

/// #22168: `ripr check` packet JSON withholds `repair_command` when the start
/// refuses a changed, called, unexercised function; keeps it for uncalled seams
/// and when a seam cap splits comparisons on one line.
#[test]
fn check_packet_formats_withhold_refused_repair_starts() -> Result<(), String> {
    let discount = |op: &str| {
        format!(
            "pub fn discount(a: u32) -> u32 {{\n    if a {op} 100 {{ 10 }} else {{ 0 }}\n}}\n\n"
        )
    };
    let fee = |op: &str| {
        format!("pub fn fee(w: u32) -> u32 {{\n    if w {op} 50 {{ 7 }} else {{ 3 }}\n}}\n")
    };
    let caller = "\npub fn total(w: u32) -> u32 {\n    fee(w)\n}\n";
    let test = "use ar::discount;\n\n#[test]\nfn big() {\n    assert!(discount(200) > 1);\n}\n";
    let read_check_json = |repo: &Repo, format: &str| -> Result<serde_json::Value, String> {
        let output = repo.ripr_output(
            &["check", "--root", ".", "--format", format, "--quiet"],
            &[],
        )?;
        if !output.status.success() {
            return Err(format!(
                "check --format {format} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(stdout.trim()).map_err(|e| format!("{e} in {stdout}"))
    };

    let repo = Repo::create(
        &format!("{}{}{caller}", discount(">"), fee(">")),
        &format!("{}{}{caller}", discount(">"), fee(">=")),
        test,
    )?;
    for format in ["repo-exposure-json", "agent-seam-packets-json"] {
        let list = if format == "repo-exposure-json" {
            "seams"
        } else {
            "packets"
        };
        let json = read_check_json(&repo, format)?;
        let command = canonical_repair_command_at_line(&json, list, 6)?;
        if command.is_some() {
            return Err(format!(
                "{format} must withhold repair_command for refused fee: {json:#}"
            ));
        }
    }

    let repo = Repo::create(
        &format!("{}{}", discount(">"), fee(">")),
        &format!("{}{}", discount(">"), fee(">=")),
        test,
    )?;
    let json = read_check_json(&repo, "repo-exposure-json")?;
    if canonical_repair_command_at_line(&json, "seams", 2)?.is_none() {
        return Err("uncalled fee must keep repair_command on discount".to_string());
    }

    let twins = |op: &str| {
        format!(
            "pub fn fee(w: u32, z: u32) -> u32 {{\n    if w {op} 50 && z > 9 {{ 7 }} else {{ 3 }}\n}}\n\npub fn total(w: u32) -> u32 {{\n    fee(w, w)\n}}\n"
        )
    };
    let limit = [("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")];
    let repo = Repo::create_uncommitted(&twins(">"), &twins(">="), "#[test]\nfn other() {}\n")?;
    let output = repo.ripr_output(
        &[
            "check",
            "--root",
            ".",
            "--format",
            "repo-exposure-json",
            "--quiet",
        ],
        &limit,
    )?;
    if !output.status.success() {
        return Err(format!(
            "check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|e| format!("{e} in {stdout}"))?;
    if canonical_repair_command_at_line(&json, "seams", 2)?.is_none() {
        return Err(
            "two comparisons on one line must keep repair_command under a seam cap".to_string(),
        );
    }
    Ok(())
}

/// #22136: the start takes no base, so with `pilot --base` the answer still
/// comes from the comparison the start makes. A narrower base must not bring
/// the refused command back, and a wider one must not withhold a working start.
#[test]
fn pilot_answers_for_the_comparison_the_start_makes() -> Result<(), String> {
    let src = |op: &str| {
        format!(
            "pub fn fee(w: u32) -> u32 {{\n    if w {op} 50 {{ 7 }} else {{ 3 }}\n}}\n\npub fn total(w: u32) -> u32 {{\n    fee(w)\n}}\n"
        )
    };
    let check_env = |repo: &Repo,
                     base: Option<&str>,
                     line: u64,
                     eligible: bool,
                     env: &[(&str, &str)]|
     -> Result<(), String> {
        let mut args = vec!["pilot", "--root", "."];
        args.extend(base.iter().flat_map(|base| ["--base", base]));
        repo.ripr_status_env(&args, env)?;
        let text = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.json"))
            .map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let fee = json["top_actionable_seams"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["line"] == line))
            .ok_or_else(|| format!("no row for fee: {json:#}"))?;
        assert_eq!(fee["repair_eligible"], eligible, "{base:?}: {fee:#}");
        let seam = fee["seam_id"].as_str().ok_or("no seam id")?;
        let args = [
            "agent",
            "repair",
            "--root",
            ".",
            "--seam-id",
            seam,
            "--phase",
            "before",
        ];
        let (code, out) = repo.ripr_status(&args)?;
        assert_eq!(code == Some(0), eligible, "{base:?}: {out}");
        Ok(())
    };
    let check = |repo: &Repo, base: Option<&str>, line: u64, eligible: bool| {
        check_env(repo, base, line, eligible, &[])
    };
    let repo = || -> Result<Repo, String> {
        let repo = Repo::create(&src(">"), &src(">="), "#[test]\nfn other() {}\n")?;
        repo.git(&["branch", "-M", "main"])?;
        repo.write("README.md", "notes\n")?;
        repo.git(&["add", "README.md"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "notes"])?;
        Ok(repo)
    };

    // No base, and the edit is on a line the seam only reads.
    let bound = |cut: &str| {
        format!(
            "pub fn fee(w: u32) -> u32 {{\n    let cut = {cut};\n    if w > cut {{ 7 }} else {{ 3 }}\n}}\n\npub fn total(w: u32) -> u32 {{\n    fee(w)\n}}\n"
        )
    };
    let other_line = Repo::create(&bound("50"), &bound("60"), "#[test]\nfn other() {}\n")?;
    check(&other_line, None, 3, false)?;

    // On a branch, the start compares with `main` and sees `fee`; the given
    // base sees only the notes.
    let narrow = repo()?;
    narrow.git(&["checkout", "-q", "-b", "feature"])?;
    narrow.git(&["branch", "-f", "main", "HEAD~2"])?;
    check(&narrow, Some("HEAD~1"), 2, false)?;

    // On `main`, the start reads the last commit, the notes; the given base
    // sees `fee` too.
    let wide = repo()?;
    check(&wide, Some("HEAD~2"), 2, true)?;

    // Pilot's seam limit cuts one of two comparisons on the line. The start
    // reads both, so check's finding names neither and the start works. With
    // one comparison on the line, the same limit keeps the refusal.
    let twins = |op: &str| {
        format!(
            "pub fn fee(w: u32, z: u32) -> u32 {{\n    if w {op} 50 && z > 9 {{ 7 }} else {{ 3 }}\n}}\n\npub fn total(w: u32) -> u32 {{\n    fee(w, w)\n}}\n"
        )
    };
    let limit = [("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")];
    for (before, after, eligible) in [
        (twins(">"), twins(">="), true),
        (src(">"), src(">="), false),
    ] {
        let repo = Repo::create(&before, &after, "#[test]\nfn other() {}\n")?;
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-q", "-b", "feature"])?;
        repo.git(&["branch", "-f", "main", "HEAD~1"])?;
        repo.write("README.md", "notes\n")?;
        repo.git(&["add", "README.md"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "notes"])?;
        check_env(&repo, Some("HEAD~1"), 2, eligible, &limit)?;
    }
    Ok(())
}

#[test]
fn check_never_reports_no_seam_where_repair_lists_seams_in_the_file() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn label(n: u32) -> &'static str {\n    match n {\n        0 => \"zero\",\n        1 => \"one\",\n        _ => \"many\",\n    }\n}\n",
        "pub fn label(n: u32) -> &'static str {\n    match n {\n        0 => \"zero\",\n        1 => \"uno\",\n        _ => \"many\",\n    }\n}\n",
        // The test takes the wildcard arm, so no test runs a literal arm
        // and repair lists seams instead of starting one (a test passing
        // `label(1)` is a match-arm repair start since #11111).
        "use ar::label;\n\n#[test]\nfn labels() {\n    assert!(!label(7).is_empty());\n}\n",
    )?;
    let repair = repo.ripr(&["repair", "--root", "."])?;
    assert!(
        repair.contains("spots in the code under"),
        "precondition, repair lists seams in src/lib.rs:\n{repair}"
    );
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("found no spot") && !check.contains("no spot in this finding's file"),
        "check must not claim there is no seam while repair lists seams:\n{check}"
    );
    assert!(
        check.contains(
            "spots in this finding's file, but could not tie one to this finding's changed line"
        ),
        "check must name the one reason it cannot bind a seam:\n{check}"
    );
    Ok(())
}

#[test]
fn untied_count_does_not_claim_gripped_sibling_is_repairable() -> Result<(), String> {
    let sibling = "\npub fn doubled(x: i32) -> i32 {\n    x * 2\n}\n";
    let old = format!(
        "pub fn label(n: u32) -> &'static str {{\n    match n {{\n        0 => \"zero\",\n        1 => \"one\",\n        _ => \"many\",\n    }}\n}}\n{sibling}"
    );
    let new = old.replace("1 => \"one\"", "1 => \"uno\"");
    let repo = Repo::create_uncommitted(
        &old,
        &new,
        // Only `doubled` is gripped; the changed `label` arm has no matching
        // test input, so check counts untied spots in the file while repair
        // counts the gripped sibling outside the changed lines.
        "use ar::doubled;\n\n#[test]\nfn doubled_works() {\n    assert_eq!(doubled(2), 4);\n}\n",
    )?;
    let repair = repo.ripr(&["repair", "--root", "."])?;
    assert!(
        repair.contains("outside your changed lines is already noticed by existing tests"),
        "gripped sibling precondition:\n{repair}"
    );
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        check.contains("spots in this finding's file, but could not tie one"),
        "unbound precondition:\n{check}"
    );
    assert!(
        !check.contains("repairable spots in this finding's file"),
        "count must not assert eligibility:\n{check}"
    );
    Ok(())
}

const GRIPPED_BOUNDARY_OLD: &str =
    "pub fn f(x: i32) -> i32 {\n    let y = if x > 10 { 1 } else { 2 };\n    y\n}\n";
const GRIPPED_BOUNDARY_NEW: &str =
    "pub fn f(x: i32) -> i32 {\n    let y = if x >= 10 { 1 } else { 2 };\n    y\n}\n";
const GRIPPED_BOUNDARY_TEST: &str = "use ar::f;\n\n#[test]\nfn a() {\n    assert_eq!(f(20), 1);\n    assert_eq!(f(10), 1);\n    assert_eq!(f(9), 2);\n}\n";

#[test]
fn gap_finding_on_a_whole_gripped_seam_names_the_disagreement_not_no_binding() -> Result<(), String>
{
    let repo = Repo::create(
        GRIPPED_BOUNDARY_OLD,
        GRIPPED_BOUNDARY_NEW,
        GRIPPED_BOUNDARY_TEST,
    )?;
    // The whole-seam reading: an empty range (#16082) keeps repair unscoped.
    let repair = repo.ripr(&["repair", "--root", ".", "--base", "HEAD"])?;
    assert!(
        repair.contains("already check it"),
        "precondition, repair reads the whole seam as gripped:\n{repair}"
    );
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("Static exposure: exposed"),
        "precondition, check reads a gap or limit, not exposed:\n{check}"
    );
    assert!(
        check.contains("`ripr check` reads a gap or limit for this change"),
        "check must name the one difference from repair:\n{check}"
    );
    assert!(
        !check.contains("could not tie one to this finding's changed line"),
        "a gripped seam that names the finding is not a missing binding:\n{check}"
    );
    Ok(())
}

/// #19534 item 1: when `ripr check` reads a gap or limit and `ripr repair`
/// has no gap to start from (the bound seam is gripped whole), `ripr check`
/// must not print a stub command for that finding. The repair view already
/// counts the surrounding code as noticed, so a stub beside the
/// conflicting-evidence advisory contradicts it.
#[test]
fn gripped_disagreement_prints_no_stub_command() -> Result<(), String> {
    let repo = Repo::create(
        GRIPPED_BOUNDARY_OLD,
        GRIPPED_BOUNDARY_NEW,
        GRIPPED_BOUNDARY_TEST,
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("no gap to start from"),
        "precondition, check names the repair disagreement:\n{check}"
    );
    assert!(
        !check.contains("ripr agent stub") && !check.contains("Write a test for it"),
        "a finding repair has no gap for must get no stub command:\n{check}"
    );
    let json = repo.ripr(&["check", "--base", "HEAD~1", "--format", "json"])?;
    assert!(
        !json.contains("stub_command"),
        "the JSON routes must not offer a stub repair refused to start:\n{json}"
    );
    Ok(())
}

/// Control for #19534 item 1: a weak boundary no seam grips whole keeps its
/// stub command, so the agreement gate does not silence ordinary gaps.
#[test]
fn ungripped_weak_boundary_keeps_its_stub_command() -> Result<(), String> {
    let repo = Repo::create(
        GRIPPED_BOUNDARY_OLD,
        GRIPPED_BOUNDARY_NEW,
        "use ar::f;\n\n#[test]\nfn a() {\n    assert_eq!(f(20), 1);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("Static exposure: exposed"),
        "precondition, check reads a gap, not exposed:\n{check}"
    );
    assert!(
        check.contains("ripr agent stub"),
        "an ungripped weak gap keeps its stub command:\n{check}"
    );
    Ok(())
}

#[test]
fn unrelated_gripped_seam_does_not_stand_in_for_the_findings_seam() -> Result<(), String> {
    // `g` is fully gripped but is not the changed owner; the changed `f`
    // boundary is not gripped by any test, so the finding's seam is not
    // gripped and the disagreement wording must not appear.
    let old = format!("{GRIPPED_BOUNDARY_OLD}\npub fn g(x: i32) -> i32 {{\n    x * 2\n}}\n");
    let new = format!("{GRIPPED_BOUNDARY_NEW}\npub fn g(x: i32) -> i32 {{\n    x * 2\n}}\n");
    let repo = Repo::create(
        &old,
        &new,
        "use ar::{f, g};\n\n#[test]\nfn a() {\n    assert_eq!(g(2), 4);\n    assert_eq!(f(20), 1);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("`ripr check` reads a gap or limit for this change"),
        "an unrelated gripped seam is not this finding's seam:\n{check}"
    );
    Ok(())
}

const LOOP_OLD: &str = "pub fn sum_to(n: u32) -> u32 {\n    let mut acc = 0;\n    for i in 0..n {\n        acc += i;\n    }\n    acc\n}\n";
const LOOP_NEW: &str = "pub fn sum_to(n: u32) -> u32 {\n    let mut acc = 0;\n    for i in 1..n {\n        acc += i;\n    }\n    acc\n}\n";
const LOOP_TEST: &str =
    "use ar::sum_to;\n\n#[test]\nfn sum_to_zero() {\n    assert_eq!(sum_to(0), 0);\n}\n";

/// #11111: with no diff to scope to (an empty `--base HEAD` range; a bare
/// repair here follows check's last-commit rescope, #16082), repair's
/// whole-seam "already check it (exposed)" names the seam it is about, so it is not read as a verdict
/// on the changed loop line that `ripr check` cannot classify.
#[test]
fn whole_seam_gripped_refusal_names_its_seam_not_the_change() -> Result<(), String> {
    let repo = Repo::create(LOOP_OLD, LOOP_NEW, LOOP_TEST)?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Changed behavior: 1..n") && !check.contains("Static exposure: exposed"),
        "precondition, check does not read the changed loop as exposed:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", ".", "--base", "HEAD"])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        repair.contains("the code at src/lib.rs:6 `acc`: ") && repair.contains("already check it"),
        "the gripped reason must name the seam it judges:\n{repair}"
    );
    Ok(())
}

const LARGEST_OLD: &str = "pub fn largest(xs: &[u32]) -> Option<u32> {\n    let mut it = xs.iter();\n    let mut best = *it.next()?;\n    for x in it {\n        if *x > best {\n            best = *x;\n        }\n    }\n    Some(best)\n}\n\npub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n";
const LARGEST_NEW: &str = "pub fn largest(xs: &[u32]) -> Option<u32> {\n    let mut it = xs.iter();\n    let mut best = *it.next()?;\n    for x in it {\n        if *x >= best {\n            best = *x;\n        }\n    }\n    Some(best)\n}\n\npub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n";
const LARGEST_TEST: &str = "use ar::{dbl, largest};\n\n#[test]\nfn largest_of_three() {\n    assert_eq!(largest(&[1, 5, 3]), Some(5));\n}\n\n#[test]\nfn doubles() {\n    assert_eq!(dbl(2), 4);\n}\n";

/// #11111: when the diff a bare `ripr check` reads is available, a gripped
/// seam the diff does not touch is counted, not cited: repair never says
/// "exposed" about an unrelated seam while check reads the change as a gap
/// or limit.
#[test]
fn bare_repair_does_not_cite_an_unrelated_gripped_seam_for_the_change() -> Result<(), String> {
    let repo = Repo::create_uncommitted(LARGEST_OLD, LARGEST_NEW, LARGEST_TEST)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Changed behavior: *x >= best")
            && !check.contains("Static exposure: exposed"),
        "precondition, check reads the changed comparison as not exposed:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        !repair.contains("already check it"),
        "an unrelated gripped seam must not stand in for the change:\n{repair}"
    );
    assert!(
        repair.contains("outside your changed lines"),
        "the omitted gripped seams must be counted, not hidden:\n{repair}"
    );
    Ok(())
}

/// #11111 (contradiction 1): a bool owner whose whole tail is the changed
/// comparison carries a predicate and a return-value seam. When `ripr check`
/// reads both as exposed, bare repair must not start a repair on the
/// return-value seam: both commands read the change as gripped.
#[test]
fn exposed_boolean_tail_is_gripped_for_both_check_and_repair() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n",
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n",
        "use ar::is_adult;\n\n#[test]\nfn adult_at_boundary() {\n    assert!(is_adult(18));\n    assert!(!is_adult(17));\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: exposed")
            && check.contains("no repair start offered: nothing to repair here"),
        "precondition, check reads the change as exposed:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(
        code,
        Some(3),
        "repair must not start on a change check reads as exposed:\n{repair}"
    );
    assert!(
        repair.contains("already check it") && !repair.contains("Ready to repair."),
        "repair must agree that no gap remains:\n{repair}"
    );
    Ok(())
}

const CONST_OLD: &str = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}\n\npub fn shout(name: &str) -> String {\n    format!(\"{name}!\")\n}\n";
const CONST_NEW: &str = "pub const GREETING: &str = \"howdy\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}\n\npub fn shout(name: &str) -> String {\n    format!(\"{name}!\")\n}\n";
const CONST_TEST: &str = "use ar::{greet, shout};\n\n#[test]\nfn greets() {\n    assert!(greet(\"a\").contains(\"a\"));\n    assert!(!shout(\"a\").is_empty());\n}\n";

/// A reader that pads the constant (`{GREETING:>8}`) can hide the change for
/// some inputs, so the changed constant keeps its own finding with no seam
/// (#11400 follows only a plain `{GREETING}` in a whole-body `format!`).
const CONST_PADDED_OLD: &str = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING:>8}, {name}\")\n}\n\npub fn shout(name: &str) -> String {\n    format!(\"{name}!\")\n}\n";
const CONST_PADDED_NEW: &str = "pub const GREETING: &str = \"howdy\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING:>8}, {name}\")\n}\n\npub fn shout(name: &str) -> String {\n    format!(\"{name}!\")\n}\n";

/// #11111 (group 2): a changed string constant has no seam of its own, so
/// `ripr check` offers no repair start for it ("no gap ID"). Bare repair must
/// not start, or offer to choose, a repair on the unchanged functions that
/// merely sit in the same file: that is a different change than the one
/// check reported.
#[test]
fn changed_constant_with_no_seam_does_not_start_repair_elsewhere() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_PADDED_OLD, CONST_PADDED_NEW, CONST_TEST)?;
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        check.contains("Changed behavior: pub const GREETING")
            && check.contains("no repair start offered: this finding has no gap ID"),
        "precondition, check offers no repair start for the constant:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(
        code,
        Some(3),
        "repair must not start a repair the changed finding does not have:\n{repair}"
    );
    assert!(
        !repair.contains("choose the change to repair")
            && !repair.contains("different repairs")
            && !repair.contains("repair_ready=true")
            && !repair.contains("Repair prepared"),
        "repair must not offer unrelated seams as the change's repair:\n{repair}"
    );
    assert!(
        repair.contains("your changed lines (src/lib.rs:1)")
            && repair.contains("not offered")
            && repair.contains("`ripr repair <seam-id>`"),
        "repair must say why nothing is offered and how to name a seam:\n{repair}"
    );
    Ok(())
}

/// #11400: when the only reader returns the constant whole in one
/// `format!`, check names that returned value and offers a start, and bare
/// repair selects the same seam, not `shout` in the same file.
#[test]
fn changed_constant_returned_whole_selects_the_same_repair_in_both() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    let id = check
        .lines()
        .find_map(|line| {
            let rest = line.trim_start().strip_prefix("ripr repair ")?;
            let id = rest.split_whitespace().next()?;
            (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
        })
        .ok_or_else(|| format!("check must offer a repair start for greet:\n{check}"))?;
    assert!(
        check.contains("Changed behavior: format!(\"{GREETING}, {name}\")"),
        "check must name greet's returned value:\n{check}"
    );
    // The change is uncommitted, so repair selects the seam and then asks
    // for the commit before starting; the selection is what must agree. The
    // refusal names the façade rerun for that seam (#14394).
    let repair = repo.ripr(&["repair", "--root", "."])?;
    assert!(
        repair.contains(&format!("ripr repair {id} --root "))
            && !repair.contains("shout")
            && !repair.contains("choose the change to repair"),
        "repair must select the seam check offered ({id}):\n{repair}"
    );
    Ok(())
}

/// The scoping applies only when the diff changes Rust production lines:
/// a diff that touches nothing but a test file keeps bare repair's
/// whole-repository selection, since nothing says which seam is "the change".
#[test]
fn test_only_diff_keeps_the_whole_repository_selection() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_OLD, CONST_TEST)?;
    repo.write("tests/t.rs", &format!("{CONST_TEST}\n// touched\n"))?;
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(
        code,
        Some(3),
        "several seams still need a choice:\n{repair}"
    );
    assert!(
        repair.contains("ripr can start 2 different repairs")
            && !repair.contains("your changed lines")
            && !repair.contains("not offered"),
        "a test-only diff must not scope the selection:\n{repair}"
    );
    Ok(())
}

/// #11111 (review note on the return-value widening): only a tail that is
/// exactly the one boundary comparison shares the predicate seam's verdict.
/// With `age >= 18 && age < 65` the assertions pin the lower boundary but not
/// the upper operand, so check does not read the change as exposed and repair
/// must keep the whole-tail return-value seam as a repair candidate rather
/// than refusing it as gripped.
#[test]
fn compound_boolean_tail_is_not_read_as_exposed_by_repair() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn is_adult(age: u32) -> bool {\n    age > 18 && age < 65\n}\n",
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18 && age < 65\n}\n",
        "use ar::is_adult;\n\n#[test]\nfn adult() {\n    assert!(is_adult(19));\n    assert!(!is_adult(18));\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("nothing to repair here"),
        "precondition, check does not read the compound change as exposed:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(code, Some(3), "several candidates need a choice:\n{repair}");
    assert!(
        repair.contains("`age >= 18 && age < 65`") && !repair.contains("already check it"),
        "the whole-tail seam must stay a candidate, not read as gripped:\n{repair}"
    );
    Ok(())
}

// Group C / D fixtures (#11111). Every case is built twice: with the change
// committed (a bare `ripr repair` has no diff to scope to) and left in the
// working tree (the diff a bare `ripr check` reads is available).

const ERR_OLD: &str = "#[derive(Debug, PartialEq)]\npub enum ParseError {\n    Empty,\n    TooLong,\n}\n\npub fn parse(s: &str) -> Result<usize, ParseError> {\n    if s.is_empty() {\n        return Err(ParseError::Empty);\n    }\n    if s.len() > 10 {\n        return Err(ParseError::Empty);\n    }\n    Ok(s.len())\n}\n";
const ERR_NEW: &str = "#[derive(Debug, PartialEq)]\npub enum ParseError {\n    Empty,\n    TooLong,\n}\n\npub fn parse(s: &str) -> Result<usize, ParseError> {\n    if s.is_empty() {\n        return Err(ParseError::Empty);\n    }\n    if s.len() > 10 {\n        return Err(ParseError::TooLong);\n    }\n    Ok(s.len())\n}\n";
const ERR_TEST: &str = "use ar::{parse, ParseError};\n\n#[test]\nfn long_input_is_too_long() {\n    assert_eq!(parse(\"abcdefghijklmnop\"), Err(ParseError::TooLong));\n}\n";

const WS_ROOT: &str = "[workspace]\nmembers = [\"wscore\", \"app\"]\nresolver = \"2\"\n";
const WS_APP_TOML: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../wscore\" }\n";
const WS_CORE_TOML: &str =
    "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const WS_APP_SRC: &str = "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price)\n}\n";
const WS_OLD: &str = "pub fn discount(price: u32) -> u32 {\n    if price > 100 {\n        price - 10\n    } else {\n        price\n    }\n}\n";
const WS_NEW: &str = "pub fn discount(price: u32) -> u32 {\n    if price >= 100 {\n        price - 10\n    } else {\n        price\n    }\n}\n";
/// #11401: the unreached fixture. A plain `wscore::discount(price)` call now
/// reads noticed in `ripr check` (RIPR-SPEC-0407), so the dependency is
/// declared under `[dev-dependencies]` only here: library code cannot see it,
/// the call is not a crate edge, and the change keeps no static path.
const WS_DEV_ONLY_APP_TOML: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nwscore = { path = \"../wscore\" }\n";
const WS_CORE_TEST: &str = "use wscore::discount;\n\n#[test]\nfn discount_at_boundary() {\n    assert_eq!(discount(100), 90);\n    assert_eq!(discount(50), 50);\n}\n";
const WS_APP_TEST: &str = "use app::checkout;\n\n#[test]\nfn checkout_at_boundary() {\n    assert_eq!(checkout(100), 90);\n}\n";

fn workspace_repo(core_tests: bool, commit_change: bool) -> Result<Repo, String> {
    let mut files = vec![
        ("Cargo.toml", WS_ROOT),
        ("app/Cargo.toml", WS_APP_TOML),
        ("app/src/lib.rs", WS_APP_SRC),
        ("wscore/Cargo.toml", WS_CORE_TOML),
        ("wscore/src/lib.rs", WS_OLD),
    ];
    if core_tests {
        files.push(("wscore/tests/t.rs", WS_CORE_TEST));
    } else {
        files.push(("app/tests/t.rs", WS_APP_TEST));
    }
    Repo::create_workspace(&files, WS_NEW, commit_change)
}

/// The workspace whose only test is in `app` and reaches `wscore` through a
/// dev-only dependency ripr does not follow: no static path
/// (#11401).
fn unreached_workspace_repo(commit_change: bool) -> Result<Repo, String> {
    Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_DEV_ONLY_APP_TOML),
            ("app/src/lib.rs", WS_APP_SRC),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            ("app/tests/t.rs", WS_APP_TEST),
        ],
        WS_NEW,
        commit_change,
    )
}

/// The whole-repository repair text for a committed fixture, with the
/// refusal asserted (exit 3). `--base HEAD` names an empty range: a bare
/// repair on this clean default branch would follow check's last-commit
/// rescope (#16082) and scope to the change.
fn refused_repair(repo: &Repo) -> Result<String, String> {
    let (code, repair) = repo.ripr_status(&["repair", "--root", ".", "--base", "HEAD"])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    Ok(repair)
}

/// Words that were internal jargon in the not-ready text (#11111).
fn assert_plain(repair: &str) {
    for jargon in [
        "repair-eligible",
        "repair target under",
        "current policy",
        "visible seam",
        "(exposed)",
    ] {
        assert!(
            !repair.contains(jargon),
            "not-ready text must be plain, found {jargon:?}:\n{repair}"
        );
    }
}

/// Group C: `ripr check` reads the change as exposed, so a bare repair that
/// can read the same diff says only that it is already gripped. It must not
/// ask for evidence or a `tests/` layout for code the change never touched.
#[test]
fn exposed_error_variant_change_repair_says_only_gripped() -> Result<(), String> {
    let committed = Repo::create(ERR_OLD, ERR_NEW, ERR_TEST)?;
    let check = committed.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: exposed")
            && check.contains("Changed behavior: return Err(ParseError::TooLong)"),
        "precondition, check reads the changed error as exposed:\n{check}"
    );
    // Negative control: with no diff to scope to, the same fixture does have
    // seams whose route is not ready, so the scoped output below is a
    // decision and not an absence of seams.
    let unscoped = refused_repair(&committed)?;
    assert!(
        unscoped.contains("missing evidence"),
        "precondition, the fixture has not-ready seams:\n{unscoped}"
    );
    assert_plain(&unscoped);

    let repo = Repo::create_uncommitted(ERR_OLD, ERR_NEW, ERR_TEST)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: exposed"),
        "precondition, check reads the working-tree change as exposed:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    // Since #11277 the changed return-value seam is graded gripped directly, so
    // the wrapper wording is not expected here (the wrapper match is pinned by
    // `wrapper_match_is_exact_and_never_looser`). This still discriminates the
    // all-gripped-only presentation: the unscoped control above has not-ready
    // spots, the scoped output must not.
    assert!(
        repair.contains("already check it")
            && !repair.contains("missing evidence")
            && !repair.contains("tests/ layout")
            && !repair.contains("repair route not ready"),
        "a gripped change must be reported as gripped only:\n{repair}"
    );
    assert_plain(&repair);
    Ok(())
}

#[test]
fn exposed_workspace_change_repair_says_only_gripped() -> Result<(), String> {
    let committed = workspace_repo(true, true)?;
    let check = committed.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: exposed")
            && check.contains("Changed behavior: price >= 100"),
        "precondition, check reads the changed comparison as exposed:\n{check}"
    );
    let unscoped = refused_repair(&committed)?;
    assert!(
        unscoped.contains("tests/ layout") && unscoped.contains("already check it"),
        "precondition, the other package lacks a tests/ folder:\n{unscoped}"
    );
    assert_plain(&unscoped);

    let repo = workspace_repo(true, false)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: exposed"),
        "precondition, check reads the working-tree change as exposed:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        repair.contains("already check it")
            && !repair.contains("missing evidence")
            && !repair.contains("tests/ layout")
            && !repair.contains("repair route not ready"),
        "a gripped change must be reported as gripped only:\n{repair}"
    );
    assert_plain(&repair);
    Ok(())
}

const BUILDER_OLD: &str = "#[derive(Default)]\npub struct Req {\n    pub url: String,\n    pub timeout: u32,\n}\n\nimpl Req {\n    pub fn new(url: &str) -> Self {\n        Req {\n            url: url.to_string(),\n            timeout: 30,\n        }\n    }\n\n    pub fn timeout(mut self, t: u32) -> Self {\n        self.timeout = t;\n        self\n    }\n}\n";
const BUILDER_NEW: &str = "#[derive(Default)]\npub struct Req {\n    pub url: String,\n    pub timeout: u32,\n}\n\nimpl Req {\n    pub fn new(url: &str) -> Self {\n        Req {\n            url: url.to_string(),\n            timeout: 30,\n        }\n    }\n\n    pub fn timeout(mut self, t: u32) -> Self {\n        self.timeout = t * 2;\n        self\n    }\n}\n";
const BUILDER_TEST: &str = "use ar::Req;\n\n#[test]\nfn builder_sets_url() {\n    let r = Req::new(\"http://x\").timeout(10);\n    assert_eq!(r.url, \"http://x\");\n}\n";

const OPTION_OLD: &str = "pub fn first_even(xs: &[i32]) -> Option<i32> {\n    xs.iter().copied().find(|x| x % 2 == 0)\n}\n";
const OPTION_NEW: &str = "pub fn first_even(xs: &[i32]) -> Option<i32> {\n    xs.iter().copied().find(|x| x % 2 == 0).or(Some(0))\n}\n";
const OPTION_TEST: &str = "use ar::first_even;\n\n#[test]\nfn none_when_all_odd() {\n    assert_eq!(first_even(&[1, 3]), None);\n    assert_eq!(first_even(&[1, 4]), Some(4));\n}\n";

const GENERIC_OLD: &str = "pub fn largest<T: PartialOrd + Copy>(xs: &[T]) -> Option<T> {\n    let mut it = xs.iter();\n    let mut best = *it.next()?;\n    for x in it {\n        if *x > best {\n            best = *x;\n        }\n    }\n    Some(best)\n}\n";
const GENERIC_NEW: &str = "pub fn largest<T: PartialOrd + Copy>(xs: &[T]) -> Option<T> {\n    let mut it = xs.iter();\n    let mut best = *it.next()?;\n    for x in it {\n        if *x >= best {\n            best = *x;\n        }\n    }\n    Some(best)\n}\n";
const GENERIC_TEST: &str = "use ar::largest;\n\n#[test]\nfn largest_of_three() {\n    assert_eq!(largest(&[1, 5, 3]), Some(5));\n}\n";

/// Group D: `ripr check` reads the change as limited or unknown, so the
/// repair refusal never claims the change is gripped. A gripped seam that is
/// a different check is counted as such, not cited as the verdict.
fn assert_limited_change_is_not_called_gripped(
    old: &str,
    new: &str,
    test: &str,
    changed_line: &str,
    gripped_note: &str,
) -> Result<(), String> {
    let committed = Repo::create(old, new, test)?;
    let check = committed.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains(changed_line) && !check.contains("Static exposure: exposed"),
        "precondition, check does not read {changed_line:?} as exposed:\n{check}"
    );
    // No diff to scope to: a gripped seam is named as itself, in plain words,
    // and says it speaks only to that spot.
    let unscoped = refused_repair(&committed)?;
    assert_plain(&unscoped);
    assert!(
        unscoped.contains("already check it"),
        "precondition, the fixture has a gripped spot:\n{unscoped}"
    );
    assert!(
        unscoped.contains("this speaks only to this spot, not to what you changed"),
        "a gripped seam must say it is not the verdict on the change:\n{unscoped}"
    );

    let repo = Repo::create_uncommitted(old, new, test)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains(changed_line) && !check.contains("Static exposure: exposed"),
        "precondition, check reads the working-tree change as not exposed:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        !repair.contains("already check it"),
        "a limited change must not be called gripped:\n{repair}"
    );
    // The gripped spot is counted, not cited: either as a different check
    // when it sits on the changed lines, or as outside them. Main listed it
    // by name as "already check it".
    assert!(
        repair.contains(gripped_note),
        "the gripped spot must be counted, not cited:\n{repair}"
    );
    // Location-specific: a spot counted as outside the change must not also
    // read as a different check on it, and the reverse.
    // #15278: a gripped spot on the changed lines that check itself reads as a
    // gap is reopened with check's reading, so it is neither a different check
    // nor outside the change.
    if gripped_note.starts_with("`ripr check` reads this changed code") {
        assert!(
            !repair.contains("different check than the one still open"),
            "a spot check reads as open is not a different check:\n{repair}"
        );
        assert!(
            !(repair.contains("outside your changed lines")
                && repair.contains("already noticed by existing tests and not listed")),
            "a spot check reads as open on the change is not counted outside it:\n{repair}"
        );
        assert_plain(&repair);
        return Ok(());
    }
    let on_change = gripped_note.contains("different check");
    assert_eq!(
        repair.contains("different check than the one still open"),
        on_change,
        "the gripped spot must be counted only where it sits:\n{repair}"
    );
    assert_eq!(
        repair.contains("outside your changed lines")
            && repair.contains("already noticed by existing tests and not listed"),
        !on_change,
        "the gripped spot must be counted only where it sits:\n{repair}"
    );
    assert_plain(&repair);
    Ok(())
}

#[test]
fn limited_loop_change_is_not_called_gripped_by_repair() -> Result<(), String> {
    assert_limited_change_is_not_called_gripped(
        LOOP_OLD,
        LOOP_NEW,
        LOOP_TEST,
        "Changed behavior: 1..n",
        "outside your changed lines is already noticed by existing tests and not listed",
    )
}

#[test]
fn limited_builder_change_is_not_called_gripped_by_repair() -> Result<(), String> {
    assert_limited_change_is_not_called_gripped(
        BUILDER_OLD,
        BUILDER_NEW,
        BUILDER_TEST,
        "Changed behavior: self.timeout = t * 2",
        "outside your changed lines are already noticed by existing tests and not listed",
    )
}

#[test]
fn limited_option_change_is_not_called_gripped_by_repair() -> Result<(), String> {
    assert_limited_change_is_not_called_gripped(
        OPTION_OLD,
        OPTION_NEW,
        OPTION_TEST,
        // #14266: the weak `.or(Some(0))` return gap leads Start here over
        // the unknown predicate on the same line; both are non-exposed.
        "Changed behavior: xs.iter().copied().find(|x| x % 2 == 0).or(Some(0))",
        "`ripr check` reads this changed code as weak",
    )
}

#[test]
fn limited_generic_change_is_not_called_gripped_by_repair() -> Result<(), String> {
    assert_limited_change_is_not_called_gripped(
        GENERIC_OLD,
        GENERIC_NEW,
        GENERIC_TEST,
        "Changed behavior: *x >= best",
        "outside your changed lines is already noticed by existing tests and not listed",
    )
}

#[test]
fn unreached_workspace_change_is_not_called_gripped_by_repair() -> Result<(), String> {
    let committed = unreached_workspace_repo(true)?;
    let check = committed.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: no path")
            && check.contains("Changed behavior: price >= 100"),
        "precondition, check finds no path from the other package's test:\n{check}"
    );
    let unscoped = refused_repair(&committed)?;
    assert_plain(&unscoped);
    assert!(
        unscoped.contains(
            "ripr does not start an automatic repair here because it could not establish"
        ) && !unscoped.contains("this kind of finding"),
        "the class refusal must be plain and name what ripr could not establish:\n{unscoped}"
    );

    let repo = unreached_workspace_repo(false)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: no path"),
        "precondition, check reads the working-tree change as no path:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        !repair.contains("already check it"),
        "a change with no static path must not be called gripped:\n{repair}"
    );
    assert_plain(&repair);
    Ok(())
}

const GUARD_OLD: &str = "pub fn check_age(age: u32) -> u32 {\n    if age > 150 {\n        panic!(\"too old\");\n    }\n    age\n}\n";
const GUARD_NEW: &str = "pub fn check_age(age: u32) -> u32 {\n    if age > 120 {\n        panic!(\"too old\");\n    }\n    age\n}\n";
const GUARD_TEST: &str =
    "use ar::check_age;\n\n#[test]\n#[should_panic]\nfn too_old() {\n    check_age(200);\n}\n";

/// #11111 (group 4, panic-guard): the changed guard is a named static
/// limitation, while the unchanged `age` tail is a separate seam that is not
/// ready. Repair used to print both reasons unlabelled, so one change read as
/// "no gap here" and "missing assertion" at once. With the diff available the
/// unchanged seam is counted, not listed, and the changed seam's reason names
/// its seam.
#[test]
fn bare_repair_does_not_list_an_unchanged_seams_missing_evidence_for_the_change()
-> Result<(), String> {
    let repo = Repo::create_uncommitted(GUARD_OLD, GUARD_NEW, GUARD_TEST)?;
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        check.contains("ripr does not report a gap here"),
        "precondition, check names the static limitation:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        repair.contains("the code at src/lib.rs:2 `age > 120`: ripr does not report a gap here"),
        "the changed seam's reason must name its seam:\n{repair}"
    );
    assert!(
        !repair.contains("a test assertion that checks the changed return value"),
        "the unchanged tail's missing evidence must not read as the change's verdict:\n{repair}"
    );
    assert!(
        repair.contains("outside your changed lines cannot start a repair either"),
        "the unchanged blocked seam must be counted, not hidden:\n{repair}"
    );
    Ok(())
}

/// The same shape with an empty range (`--base HEAD`; a bare repair on this
/// clean default branch follows check's last-commit rescope, #16082): no
/// diff is available, so repair keeps the whole-repository view, and each reason names the seam it is
/// about instead of sitting beside the other as a second verdict.
#[test]
fn whole_repository_refusals_name_the_seam_each_reason_is_about() -> Result<(), String> {
    let repo = Repo::create(GUARD_OLD, GUARD_NEW, GUARD_TEST)?;
    let (code, repair) = repo.ripr_status(&["repair", "--root", ".", "--base", "HEAD"])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        repair.contains("the code at src/lib.rs:2 `age > 120`: ripr does not report a gap here")
            && repair.contains("the code at src/lib.rs:5 `age`: repair route not ready"),
        "each refusal must name its own seam:\n{repair}"
    );
    assert!(
        !repair.contains("outside your changed lines"),
        "without a diff nothing is scoped:\n{repair}"
    );
    Ok(())
}

const EXACT_ERR_OLD: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Neg,\n    Bad,\n}\n\npub fn fail(x: i32) -> Result<i32, E> {\n    return Err(E::Neg);\n}\n";
const EXACT_ERR_NEW: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Neg,\n    Bad,\n}\n\npub fn fail(x: i32) -> Result<i32, E> {\n    return Err(E::Bad);\n}\n";

/// A changed `return Err(E::Bad)` whose test pins exactly `E::Bad`: the
/// error-variant seam is strongly gripped and check reads the change as
/// exposed, so repair must grade the return-value seam over the same
/// expression as gripped too, not as "missing evidence" (#11111,
/// error-variant-strong).
#[test]
fn exact_err_variant_pin_grips_the_return_value_seam_for_check_and_repair() -> Result<(), String> {
    let repo = Repo::create(
        EXACT_ERR_OLD,
        EXACT_ERR_NEW,
        "use ar::{fail, E};\n\n#[test]\nfn fails_bad() {\n    assert!(matches!(fail(1), Err(E::Bad)));\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: exposed")
            && check.contains("no repair start offered: nothing to repair here"),
        "precondition, check reads the change as exposed:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert_eq!(
        code,
        Some(3),
        "repair must not start on a change check reads as exposed:\n{repair}"
    );
    assert!(
        repair.contains(
            "the code at src/lib.rs:8 `return Err(E::Bad)`: existing tests already check it"
        ) && !repair.contains("missing evidence")
            && !repair.contains("repair_ready=true"),
        "repair must agree that no gap remains on the return-value seam:\n{repair}"
    );
    Ok(())
}

/// Discriminating negative: a pin on the sibling variant does not grip the
/// changed `Err(E::Bad)`, so the return-value seam keeps its missing-evidence
/// refusal exactly as before and no start is added.
#[test]
fn sibling_err_variant_pin_leaves_the_return_value_seam_weak() -> Result<(), String> {
    let repo = Repo::create(
        EXACT_ERR_OLD,
        EXACT_ERR_NEW,
        "use ar::{fail, E};\n\n#[test]\nfn fails_neg() {\n    assert!(matches!(fail(1), Err(E::Neg)));\n}\n",
    )?;
    let (_, repair) = repo.ripr_status(&["repair", "--root", "."])?;
    assert!(
        repair.contains(
            "the code at src/lib.rs:8 `return Err(E::Bad)`: repair route not ready (missing evidence: a test assertion that checks the changed return value)"
        ),
        "a sibling-variant pin must not grip the changed return value:\n{repair}"
    );
    assert!(
        !repair.contains("repair_ready=true"),
        "no start is added:\n{repair}"
    );
    Ok(())
}

/// #15278: the regex `is_word_byte` shape. Tests elsewhere in the repository
/// pin the whole match seam, so the seam inventory used to read the arm as
/// already gripped, while `ripr check` reads the changed arm as weak (no test
/// input selects the changed digit range). Bare repair must not say "the existing tests already
/// check it, and `ripr check` reports the same" while check reports a gap.
const WORD_OLD: &str = "pub fn is_word_byte(c: u8) -> bool {\n    match c {\n        b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => true,\n        _ => false,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn word_byte() {\n        assert!(is_word_byte(b'a'));\n        assert!(!is_word_byte(b'-'));\n    }\n}\n";
const WORD_TEST: &str = "use ar::is_word_byte;\n\n#[test]\nfn pins() {\n    assert_eq!(is_word_byte(b'a'), true);\n    assert_eq!(is_word_byte(b'-'), false);\n}\n";

#[test]
fn repair_never_says_check_reports_the_same_while_check_reports_a_weak_gap() -> Result<(), String> {
    let new = WORD_OLD.replace("b'0'..=b'9'", "b'1'..=b'9'");
    let repo = Repo::create(WORD_OLD, &new, WORD_TEST)?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: weak"),
        "precondition, check reports a weak gap on the changed arm:\n{check}"
    );
    let (code, repair) = repo.ripr_status(&["repair", "--root", ".", "--base", "HEAD~1"])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        !repair.contains("Nothing to do")
            && !repair.contains("reports the same")
            && !repair.contains("already check it"),
        "repair must not call a change check reads as weak already checked:\n{repair}"
    );
    // Since #18957 the byte-literal arm is read like an integer arm: the
    // inputs `b'a'` and `b'-'` select it or not the same way under both
    // patterns, so the seam keeps its grip elsewhere. Repair then repeats
    // check's weak reading, says that grip does not close it, and names the
    // by-hand next step, instead of contradicting check.
    assert!(
        repair.contains("`ripr check` reads this changed code as weak")
            && repair.contains("do not close that")
            && repair.contains("write or strengthen the test by hand"),
        "repair must name check's reading and the by-hand next step:\n{repair}"
    );
    Ok(())
}

// #15278 item 1: the same disagreement on the explicit surfaces. `a + b` to
// `a - b` with only `total(0, 0) == 0` is weak for check (the inputs cannot
// tell the two apart), while the inventory reads the returned value as pinned.
const SUM_OLD: &str = "pub fn total(a: i32, b: i32) -> i32 {\n    a + b\n}\n";
const SUM_NEW: &str = "pub fn total(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
const SUM_TEST: &str =
    "use ar::total;\n\n#[test]\nfn zero() {\n    assert_eq!(total(0, 0), 0);\n}\n";

/// The id of the one finding `ripr check --format json` reports.
fn only_finding_id(repo: &Repo) -> Result<String, String> {
    let json = repo.ripr(&["check", "--format", "json"])?;
    let (_, tail) = json
        .split_once("\"id\": \"probe:")
        .ok_or_else(|| format!("check JSON names no probe finding:\n{json}"))?;
    let (id, _) = tail
        .split_once('"')
        .ok_or_else(|| format!("unterminated finding id:\n{json}"))?;
    Ok(format!("probe:{id}"))
}

fn weak_sum_repo() -> Result<Repo, String> {
    let repo = Repo::create_uncommitted(SUM_OLD, SUM_NEW, SUM_TEST)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: weak"),
        "precondition, check reports a weak gap on the changed return:\n{check}"
    );
    Ok(repo)
}

#[test]
fn repair_by_finding_id_never_says_already_checked_while_check_reports_a_weak_gap()
-> Result<(), String> {
    let repo = weak_sum_repo()?;
    let id = only_finding_id(&repo)?;
    let (code, repair) = repo.ripr_status(&["repair", &id, "--root", "."])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        !repair.contains("already check it") && !repair.contains("no gap to repair"),
        "repair must not call check's own weak finding already checked:\n{repair}"
    );
    assert!(
        repair.contains("`ripr check` reads this changed code as weak")
            && repair.contains("write or strengthen the test by hand"),
        "repair must name check's reading and the by-hand next step:\n{repair}"
    );
    Ok(())
}

#[test]
fn stub_never_says_tests_already_discriminate_while_check_reports_a_weak_gap() -> Result<(), String>
{
    let repo = weak_sum_repo()?;
    let stub = repo.ripr(&[
        "agent",
        "stub",
        "--root",
        ".",
        "--at",
        "src/lib.rs:2",
        "--kind",
        "return_value",
    ])?;
    assert!(
        !stub.contains("existing tests already discriminate it")
            && !stub.contains("not evidence of a missing discriminator"),
        "the stub must not call a change check reads as weak already discriminated:\n{stub}"
    );
    assert!(
        stub.contains("`ripr check` reads your changed code there as weak (weakly_exposed)")
            && stub.contains("this stub is for that gap"),
        "the stub must name check's reading:\n{stub}"
    );
    let json = repo.ripr(&[
        "agent",
        "stub",
        "--root",
        ".",
        "--at",
        "src/lib.rs:2",
        "--kind",
        "return_value",
        "--json",
    ])?;
    assert!(
        json.contains("\"grip_class\": \"strongly_gripped\"")
            && json.contains("\"classification\": \"weakly_exposed\""),
        "the JSON keeps the inventory class and carries check's class:\n{json}"
    );
    Ok(())
}

#[test]
fn pilot_never_says_no_test_to_add_while_check_reports_a_weak_gap() -> Result<(), String> {
    let repo = weak_sum_repo()?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        !pilot.contains("so there is no test to add"),
        "pilot must not say there is no test to add while check reports a gap:\n{pilot}"
    );
    assert!(
        pilot.contains("but `ripr check` reads your changed code there as a gap or cannot tell")
            && pilot.contains("Pilot ranked no gap, but `ripr check` reads your changed code")
            && pilot.contains("run `ripr check --root "),
        "pilot must point at check's reading of the change:\n{pilot}"
    );
    Ok(())
}

const PRICING_OLD: &str = "pub fn discount(rate: f64) -> f64 {\n    if rate > 0.5 {\n        0.5\n    } else {\n        rate\n    }\n}\n\npub fn label(total: f64) -> String {\n    format!(\"total: {total}\")\n}\n";

const PRICING_TEST: &str = "use ar::discount;\n\n#[test]\nfn small_rate_is_kept() {\n    assert_eq!(discount(0.2), 0.2);\n}\n\n#[test]\nfn large_rate_is_capped() {\n    assert!(discount(0.9) > 0.0);\n}\n";

/// `pilot`'s terminal `current change:` line.
fn pilot_change_line(pilot: &str) -> Result<&str, String> {
    pilot
        .lines()
        .find(|line| line.trim_start().starts_with("current change: "))
        .ok_or_else(|| format!("pilot printed no current change line:\n{pilot}"))
}

/// #16230: one commit changes `discount`'s capped return and `label`'s
/// text, and the tests observe neither. The capped-rate test enters the
/// `if` with a loose assertion, so the seam view still credits `discount`
/// (#18636 reads an `if` no related call enters as activation unknown). `ripr check` reads the changed
/// return as weak; pilot's whole-spot reading credits the test's exact pin on
/// `discount`. Both lead with the unreached `label` (#21212), and pilot must
/// still say that check reads another changed spot as a gap, so the difference
/// is not silent.
#[test]
fn pilot_names_checks_reading_of_another_changed_gap() -> Result<(), String> {
    let new = PRICING_OLD
        .replace("        0.5\n", "        0.6\n")
        .replace("\"total: ", "\"Total: ");
    let repo = Repo::create(PRICING_OLD, &new, PRICING_TEST)?;
    let check = repo.ripr(&["check"])?;
    let (_, start) = check
        .split_once("Start here:")
        .ok_or_else(|| format!("check named no starting point:\n{check}"))?;
    let (start, hidden) = start
        .split_once("Hidden:")
        .ok_or_else(|| format!("check hid no finding:\n{check}"))?;
    assert!(
        start.contains("File: ./src/lib.rs:10") && start.contains("Static exposure: no path"),
        "precondition, check leads with the unreached label (#21212):\n{check}"
    );
    assert!(
        hidden.contains("./src/lib.rs:3 (weak"),
        "precondition, check still lists the weak changed return:\n{check}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("src/lib.rs:10 label"),
        "precondition, pilot leads with the unreached label:\n{pilot}"
    );
    let line = pilot_change_line(&pilot)?;
    assert!(
        line.contains("part of it (this gap is on a line changed since HEAD~1)")
            && line.contains("`ripr check` reads 1 other changed spot as a gap or cannot tell")
            && line
                .contains("so check's Start here can name a different gap: run ripr check --root "),
        "pilot must name check's reading of the other changed spot:\n{pilot}"
    );
    let md = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.md"))
        .map_err(|e| e.to_string())?;
    assert!(
        md.contains("`ripr check` reads 1 other changed spot as a gap or cannot tell"),
        "the Markdown summary carries the same clause:\n{md}"
    );
    Ok(())
}

/// #16230 control: with only `label` changed, check and pilot both lead with
/// it and no gripped changed spot carries another reading, so pilot adds no
/// clause.
#[test]
fn pilot_adds_no_check_clause_when_check_leads_with_the_same_gap() -> Result<(), String> {
    let new = PRICING_OLD.replace("\"total: ", "\"Total: ");
    let repo = Repo::create(PRICING_OLD, &new, PRICING_TEST)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("File: ./src/lib.rs:10"),
        "precondition, check leads with the unreached label:\n{check}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("src/lib.rs:10 label"),
        "precondition, pilot leads with the unreached label:\n{pilot}"
    );
    let line = pilot_change_line(&pilot)?;
    assert_eq!(
        line.trim(),
        "current change: part of it (this gap is on a line changed since HEAD~1)",
        "{pilot}"
    );
    Ok(())
}

const PRICING_ONE_TEST: &str = "use ar::discount;\n\n#[test]\nfn small_rate_is_kept() {\n    assert_eq!(discount(0.2), 0.2);\n}\n";

/// #16230: the same commit with only the small-rate test. No test enters the
/// `if`, so pilot withholds the capped return as unclear and never ranks it,
/// while `ripr check` still reads the changed return as weak. Pilot must say
/// that check reads the spot it holds back as a gap.
#[test]
fn pilot_names_checks_reading_of_a_changed_spot_it_withholds() -> Result<(), String> {
    let new = PRICING_OLD
        .replace("        0.5\n", "        0.6\n")
        .replace("\"total: ", "\"Total: ");
    let repo = Repo::create(PRICING_OLD, &new, PRICING_ONE_TEST)?;
    let check = repo.ripr(&["check"])?;
    let (_, start) = check
        .split_once("Start here:")
        .ok_or_else(|| format!("check named no starting point:\n{check}"))?;
    assert!(
        start.contains("File: ./src/lib.rs:10") && check.contains("./src/lib.rs:3 (weak"),
        "precondition, check leads with the unreached label and lists the weak return (#21212):\n{check}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("src/lib.rs:10 label") && pilot.contains("withheld: 1 spot"),
        "precondition, pilot leads with the unreached label and withholds one spot:\n{pilot}"
    );
    let clause = "`ripr check` reads 1 other changed spot as a gap, which pilot holds back because its whole-spot reading cannot tell";
    let line = pilot_change_line(&pilot)?;
    assert!(
        line.contains("part of it (this gap is on a line changed since HEAD~1)")
            && line.contains(clause)
            && line
                .contains("so check's Start here can name a different gap: run ripr check --root "),
        "pilot must name check's reading of the changed spot it withholds:\n{pilot}"
    );
    assert_eq!(
        line.matches("run ripr check --root ").count(),
        1,
        "the line names the check command once:\n{pilot}"
    );
    let md = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.md"))
        .map_err(|e| e.to_string())?;
    assert!(
        md.contains(clause),
        "the Markdown summary carries the same clause:\n{md}"
    );
    Ok(())
}

/// #16230 control: the withheld capped return is off the change when only
/// `label` changed, so check has no reading of it and pilot adds no clause.
#[test]
fn pilot_adds_no_check_clause_for_a_withheld_spot_off_the_change() -> Result<(), String> {
    let new = PRICING_OLD.replace("\"total: ", "\"Total: ");
    let repo = Repo::create(PRICING_OLD, &new, PRICING_ONE_TEST)?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("src/lib.rs:10 label") && pilot.contains("withheld: 2 spots"),
        "precondition, pilot leads with the unreached label and withholds two spots:\n{pilot}"
    );
    let line = pilot_change_line(&pilot)?;
    assert_eq!(
        line.trim(),
        "current change: part of it (this gap is on a line changed since HEAD~1)",
        "{pilot}"
    );
    Ok(())
}

/// #16082: on a clean checkout of the comparison base, bare human `ripr
/// check` analyzes the last commit. Repair, stub and pilot scope to that same
/// range, so the committed weak change keeps the agreement the uncommitted
/// fixture above proves. Before #16082 all three read the empty default range
/// and kept the inventory's "already checked" reading.
#[test]
fn clean_default_branch_repair_stub_and_pilot_follow_checks_last_commit() -> Result<(), String> {
    let repo = Repo::create(SUM_OLD, SUM_NEW, SUM_TEST)?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("analyzed the last commit (--base HEAD~1)")
            && check.contains("Static exposure: weak"),
        "precondition, bare check falls back to the last commit and reports the weak gap:\n{check}"
    );
    let structured = repo.ripr(&["check", "--format", "json"])?;
    assert!(
        !structured.contains("\"id\": \"probe:"),
        "structured formats keep their empty-range contract:\n{structured}"
    );
    let json = repo.ripr(&["check", "--format", "json", "--base", "HEAD~1"])?;
    let (_, tail) = json
        .split_once("\"id\": \"probe:")
        .ok_or_else(|| format!("check JSON names no probe finding:\n{json}"))?;
    let (id, _) = tail
        .split_once('"')
        .ok_or_else(|| format!("unterminated finding id:\n{json}"))?;
    let id = format!("probe:{id}");

    let (code, repair) = repo.ripr_status(&["repair", &id, "--root", "."])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        !repair.contains("already check it") && !repair.contains("no gap to repair"),
        "repair must not call check's weak finding already checked:\n{repair}"
    );
    assert!(
        repair.contains("`ripr check` reads this changed code as weak"),
        "repair must name check's reading of the last commit:\n{repair}"
    );

    let stub = repo.ripr(&[
        "agent",
        "stub",
        "--root",
        ".",
        "--at",
        "src/lib.rs:2",
        "--kind",
        "return_value",
    ])?;
    assert!(
        !stub.contains("existing tests already discriminate it")
            && stub.contains("`ripr check` reads your changed code there as weak (weakly_exposed)"),
        "the stub must name check's reading of the last commit:\n{stub}"
    );

    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        !pilot.contains("so there is no test to add")
            && pilot.contains("Pilot ranked no gap, but `ripr check` reads your changed code"),
        "pilot must point at check's reading of the last commit:\n{pilot}"
    );
    Ok(())
}

/// #16146: count the real classifier calls for the finding on the last
/// commit. The default range itself is empty. Repeating the default check
/// therefore classifies this exact probe twice, even with warm file facts.
#[test]
fn clean_default_branch_consumers_classify_the_changed_probe_once() -> Result<(), String> {
    let repo = Repo::create(SUM_OLD, SUM_NEW, SUM_TEST)?;
    let check = repo.ripr_output(&["check", "--format", "json", "--base", "HEAD~1"], &[])?;
    assert!(check.status.success());
    let document: serde_json::Value =
        serde_json::from_slice(&check.stdout).map_err(|e| e.to_string())?;
    let id = document["findings"][0]["id"]
        .as_str()
        .ok_or("missing changed finding")?;
    for (args, code) in [
        (vec!["repair"], 3),
        (vec!["repair", id], 3),
        (
            vec![
                "agent",
                "stub",
                "--at",
                "src/lib.rs:2",
                "--kind",
                "return_value",
            ],
            0,
        ),
        (vec!["pilot"], 0),
    ] {
        let output = repo.ripr_output(&args, &[("RIPR_PROBE_READ_TRACE", "1")])?;
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        let mut classified = 0;
        for row in String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter_map(|line| line.strip_prefix("ripr_probe_read_trace "))
        {
            let row: serde_json::Value = serde_json::from_str(row).map_err(|e| e.to_string())?;
            if row["probe_id"].as_str() == Some(id) {
                assert_eq!(row["classification_returned"], true, "{args:?}: {id}");
                classified += 1;
            }
        }
        assert_eq!(classified, 1, "{args:?}: completed classifications of {id}");
    }
    Ok(())
}

/// #16082 control: an explicit `--base` names the range, so a clean
/// checkout compared with itself is not rescoped. Repair keeps the empty
/// range and says nothing differs from that base.
#[test]
fn explicit_base_on_clean_default_branch_is_not_rescoped() -> Result<(), String> {
    let repo = Repo::create(SUM_OLD, SUM_NEW, SUM_TEST)?;
    let (_, repair) = repo.ripr_status(&["repair", "--root", ".", "--base", "HEAD"])?;
    assert!(
        repair.contains("because nothing differs from `HEAD`"),
        "an explicit base must keep its own empty range:\n{repair}"
    );
    Ok(())
}

/// #16082 controls: check stays the authority on the rescope. A last commit
/// that check's own intake refuses (over the diff line limit) or does not
/// count (only ripr's own reports) leaves check on its empty default range,
/// and repair and pilot stay there too instead of scoping to the raw patch.
#[test]
fn last_commit_check_does_not_accept_keeps_repair_and_pilot_unscoped() -> Result<(), String> {
    let over = Repo::create(SUM_OLD, SUM_NEW, SUM_TEST)?;
    // ripr does not analyze a README, so ten times the limit applies (#23517).
    over.write("README.md", &"line\n".repeat(60))?;
    over.git(&["add", "README.md"])?;
    over.git(&["commit", "-q", "--no-gpg-sign", "--amend", "--no-edit"])?;
    let limit = [("RIPR_MAX_DIFF_CHANGED_LINES", "5")];
    let (_, check) = over.ripr_status_env(&["check"], &limit)?;
    assert!(
        !check.contains("analyzed the last commit"),
        "precondition, check's intake refuses the oversized last commit:\n{check}"
    );
    let (_, repair) = over.ripr_status_env(&["repair", "--root", "."], &limit)?;
    assert!(
        repair.contains("could not tell which lines you changed"),
        "repair must stay on check's empty range:\n{repair}"
    );

    let reports = Repo::create_uncommitted(SUM_NEW, SUM_NEW, SUM_TEST)?;
    std::fs::create_dir_all(reports.0.join("target/ripr/pilot")).map_err(|e| e.to_string())?;
    reports.write("target/ripr/pilot/pilot-summary.md", "# report\n")?;
    reports.git(&["add", "-f", "target/ripr/pilot/pilot-summary.md"])?;
    reports.git(&["commit", "-q", "--no-gpg-sign", "-m", "reports"])?;
    let check = reports.ripr(&["check"])?;
    assert!(
        !check.contains("analyzed the last commit"),
        "precondition, check does not count ripr's own reports:\n{check}"
    );
    let repair = reports.ripr(&["repair", "--root", "."])?;
    assert!(
        repair.contains("could not tell which lines you changed"),
        "repair must stay on check's empty range:\n{repair}"
    );
    let pilot = reports.ripr(&["pilot", "--root", "."])?;
    assert!(
        !pilot.contains("HEAD~1"),
        "pilot must not report the report-only commit as the change:\n{pilot}"
    );
    Ok(())
}

/// Discriminating negative: a change check reads as exposed keeps every
/// surface's "already checked" wording.
#[test]
fn an_exposed_change_keeps_the_already_checked_wording_on_every_surface() -> Result<(), String> {
    let repo = Repo::create_uncommitted(
        "pub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n",
        "pub fn dbl(x: i32) -> i32 {\n    x * 3\n}\n",
        "use ar::dbl;\n\n#[test]\nfn exact() {\n    assert_eq!(dbl(2), 6);\n}\n",
    )?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: exposed"),
        "precondition, check reads exposed:\n{check}"
    );
    let id = only_finding_id(&repo)?;
    let (code, repair) = repo.ripr_status(&["repair", &id, "--root", "."])?;
    assert_eq!(code, Some(3), "repair must not start:\n{repair}");
    assert!(
        repair.contains("existing tests already check it")
            && !repair.contains("`ripr check` reads this changed code as"),
        "an exposed change stays already checked:\n{repair}"
    );
    let stub = repo.ripr(&[
        "agent",
        "stub",
        "--root",
        ".",
        "--at",
        "src/lib.rs:2",
        "--kind",
        "return_value",
    ])?;
    assert!(
        stub.contains("existing tests already discriminate it")
            && !stub.contains("`ripr check` reads your changed code"),
        "an exposed change keeps the strongly gripped disclosure:\n{stub}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("No gap was found, so there is no test to add")
            && !pilot.contains("but `ripr check` reads"),
        "an exposed change keeps pilot's no-gap closing line:\n{pilot}"
    );
    Ok(())
}

// Not-ready burn-down (#11111): the closing step of a bare-repair refusal
// follows what `ripr check` says about the change.

/// An exposed change: repair says there is nothing to do, not that `ripr
/// check` names a gap to test by hand.
#[test]
fn exposed_change_refusal_says_nothing_to_do() -> Result<(), String> {
    let repo = Repo::create_uncommitted(
        "pub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n",
        "pub fn dbl(x: i32) -> i32 {\n    x * 3\n}\n",
        "use ar::dbl;\n\n#[test]\nfn exact() {\n    assert_eq!(dbl(2), 6);\n}\n",
    )?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: exposed"),
        "precondition, check reads exposed:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        repair.contains("Nothing to do for this change: the existing tests already check it")
            && !repair.contains("names a gap in it to test by hand"),
        "an exposed change must close with nothing to do:\n{repair}"
    );
    Ok(())
}

/// A change on lines with no repairable code (a loop range) leads with that
/// and closes with a hand-written test, not a generic repository route.
#[test]
fn change_with_no_repairable_code_says_so_first() -> Result<(), String> {
    let repo = Repo::create_uncommitted(LOOP_OLD, LOOP_NEW, LOOP_TEST)?;
    let repair = refused_repair(&repo)?;
    assert!(
        repair
            .contains("your changed lines (src/lib.rs:3) touch no code ripr can start a repair on")
            && repair.contains("Next: write a test for this change by hand")
            && !repair.contains("names a gap in it to test by hand"),
        "the refusal must lead with the change and close with a hand-written test:\n{repair}"
    );
    Ok(())
}

/// A route-not-ready async owner: repair names why no fill-in skeleton is
/// offered (as `ripr check` does) instead of a stub command that refuses.
#[test]
fn async_route_refusal_does_not_offer_a_stub_that_refuses() -> Result<(), String> {
    let repo = Repo::create_uncommitted(
        "pub async fn fetch_len(s: &str) -> usize {\n    s.len()\n}\n",
        "pub async fn fetch_len(s: &str) -> usize {\n    s.len() + 1\n}\n",
        "use ar::fetch_len;\n\n#[test]\nfn builds_future() {\n    let _f = fetch_len(\"abc\");\n}\n",
    )?;
    let repair = refused_repair(&repo)?;
    assert!(
        repair.contains("ripr cannot write a fill-in skeleton here because the owner is async")
            && !repair.contains("--kind return_value"),
        "repair must not offer a stub the stub command refuses:\n{repair}"
    );
    let stub = repo.ripr(&[
        "agent",
        "stub",
        "--root",
        ".",
        "--at",
        "src/lib.rs:2",
        "--kind",
        "return_value",
    ])?;
    assert!(
        stub.contains("async"),
        "precondition, the stub command itself refuses the async owner:\n{stub}"
    );
    Ok(())
}

/// #13636 (A): with the production change still uncommitted, `ripr repair`
/// refuses to start, so `ripr check` names the commit step before the repair
/// start it prints. Once the change is committed, the commit step disappears.
#[test]
fn uncommitted_change_check_names_the_commit_step_before_the_repair_start() -> Result<(), String> {
    let dirty = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let check = dirty.ripr(&["check", "--base", "HEAD"])?;
    let commit_at = check
        .find("Commit your production change first")
        .ok_or_else(|| format!("check must name the commit step:\n{check}"))?;
    let start_at = check
        .find("\n  ripr repair ")
        .ok_or_else(|| format!("check must still name the repair start:\n{check}"))?;
    assert!(
        commit_at < start_at,
        "the commit step must come before the repair start:\n{check}"
    );
    assert!(
        check.contains("--literal-pathspecs commit -m \"<message>\" -- src/lib.rs"),
        "the commit step must name the uncommitted production file:\n{check}"
    );
    // The commit step is the reason the start would refuse today.
    let (code, repair) = dirty.ripr_status(&["repair", "--root", "."])?;
    assert_ne!(code, Some(0), "repair must refuse while dirty:\n{repair}");
    assert!(
        repair.contains("ripr repair needs your source changes committed first")
            && repair.contains("Uncommitted: src/lib.rs"),
        "repair must refuse for the same file check names:\n{repair}"
    );

    let json = dirty.ripr(&["check", "--base", "HEAD", "--format", "json"])?;
    let repair = json_repair_route(&json)?;
    assert_eq!(
        repair["status"], "blocked_uncommitted",
        "the JSON repair route must say the start is blocked:\n{json}"
    );
    assert_eq!(
        repair["uncommitted_files"],
        serde_json::json!(["src/lib.rs"]),
        "the JSON repair route must name the uncommitted file:\n{json}"
    );
    assert!(
        repair.get("command").is_none(),
        "a blocked start must carry no runnable command:\n{json}"
    );

    let committed = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let check = committed.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("\n  ripr repair ") && !check.contains("Commit your production change"),
        "a committed change needs no commit step:\n{check}"
    );
    Ok(())
}

/// #16518: `git commit -- <paths>` records each worktree copy, so when the
/// production file the start refuses over is staged apart from its worktree
/// copy (`MM`), the commit `ripr check` used to print would replace the staged
/// work. Check then prints no commit and no start, names the reasons and the
/// read-only staged diff pilot prints for the same file (#16409), and leaves
/// the staged blob untouched. The positive control (the same file only
/// unstaged) keeps the commit step.
#[test]
fn check_never_prints_a_commit_over_a_file_staged_apart() -> Result<(), String> {
    const STAGED: &str = "pub const GREETING: &str = \"hiya\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}\n\npub fn shout(name: &str) -> String {\n    format!(\"{name}!\")\n}\n";
    let control = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let check = control.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        check.contains("--literal-pathspecs commit -m \"<message>\" -- src/lib.rs"),
        "control: an only-unstaged file keeps the commit step:\n{check}"
    );

    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    repo.write("src/lib.rs", STAGED)?;
    repo.git(&["add", "src/lib.rs"])?;
    repo.write("src/lib.rs", CONST_NEW)?;
    let status = repo.git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
    assert!(
        status.starts_with("MM "),
        "precondition, src/lib.rs is staged apart: {status:?}"
    );
    let staged_blob = repo.git_stdout(&["rev-parse", ":src/lib.rs"])?;
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    let inspect = format!(
        "git -C {} --literal-pathspecs diff --cached -- src/lib.rs",
        repo.canonical_root()?
    );
    assert!(
        !check.contains("--literal-pathspecs commit")
            && !check.contains("\n  ripr repair ")
            && !check.contains("Commit your production change first"),
        "check prints no commit and no start over the staged copy:\n{check}"
    );
    assert!(
        check.contains("no commit ripr can print records your files as they are")
            && check.contains("`src/lib.rs` has staged changes that differ from its working copy")
            && check.contains(&inspect)
            && check.contains("rerun `ripr check`"),
        "check names the reason and the read-only staged diff:\n{check}"
    );
    let json = repo.ripr(&["check", "--base", "HEAD", "--format", "json"])?;
    assert!(
        !json.contains("--literal-pathspecs commit") && !json.contains("\"ripr repair "),
        "the JSON carries no commit and no start:\n{json}"
    );
    match json_repair_route(&json) {
        Ok(route) => {
            return Err(format!(
                "a refused route must carry no repair entry: {route}\n{json}"
            ));
        }
        Err(error) => assert!(
            error.starts_with("the finding route must carry a repair entry:"),
            "expected the missing-repair error, got: {error}"
        ),
    }
    assert_eq!(
        repo.git_stdout(&["rev-parse", ":src/lib.rs"])?,
        staged_blob,
        "producing the output leaves the staged blob untouched"
    );
    Ok(())
}

/// #16519: the start refuses an uncommitted test file the dirty-premise
/// preflight defers to its exact surface check: the selected test file ("The
/// test file ... has uncommitted changes") or one outside the packet's surface
/// ("Uncommitted: ..."). `ripr check` names that file's commit before the
/// start, calls it a change rather than a production change, and blocks the
/// JSON route. The printed start refuses today and begins after the printed
/// commit.
#[test]
fn check_names_the_commit_a_dirty_test_file_needs_before_the_start() -> Result<(), String> {
    const OTHER_TEST: &str = "#[test]\nfn other() {}\n";
    for file in ["tests/t.rs", "tests/other.rs"] {
        let repo = Repo::create_with_base_files(
            CONST_OLD,
            CONST_NEW,
            CONST_TEST,
            true,
            &[("tests/other.rs", OTHER_TEST)],
        )?;
        let text = std::fs::read_to_string(repo.0.join(file)).map_err(|e| e.to_string())?;
        repo.write(file, &format!("{text}// still editing\n"))?;
        let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
        assert!(
            check.contains("Commit your change first (the repair start refuses")
                && !check.contains("production change"),
            "{file}: check names the commit as a change:\n{check}"
        );
        let (commit_root, commit_files) = printed_commit(&check)?;
        assert_eq!(commit_files, vec![file.to_string()], "{file}:\n{check}");
        let json = repo.ripr(&["check", "--base", "HEAD~1", "--format", "json"])?;
        let route = json_repair_route(&json)?;
        assert_eq!(route["status"], "blocked_uncommitted", "{file}:\n{json}");
        assert_eq!(
            route["uncommitted_files"],
            serde_json::json!([file]),
            "{file}:\n{json}"
        );
        assert!(route.get("command").is_none(), "{file}:\n{json}");

        let id = offered_repair_id(&check)
            .ok_or_else(|| format!("{file}: check prints the start:\n{check}"))?;
        let (code, refused) = repo.ripr_status(&["repair", &id, "--root", "."])?;
        assert_ne!(code, Some(0), "{file}: the start refuses today:\n{refused}");
        assert!(
            refused.contains(file),
            "{file}: it refuses that file:\n{refused}"
        );
        run_printed_commit(&repo, &commit_root, &commit_files)?;
        let (code, started) = repo.ripr_status(&["repair", &id, "--root", "."])?;
        assert_eq!(
            code,
            Some(0),
            "{file}: after the printed commit the start begins:\n{started}"
        );
    }
    Ok(())
}

/// #16518 review: a dirty premise at a standalone nested Cargo project (check's
/// top-level gate keeps that root) prints no commit step: the attempt refuses
/// every root that is not the exact Git top-level once a commit is due, and the
/// hazard read cannot verify the files from it. Check names the top-level as
/// pilot does (`pilot_at_a_subdirectory_root_prints_no_commit_step_and_no_runnable_start`)
/// instead of calling the copies unreadable.
#[test]
fn check_at_a_standalone_nested_root_names_the_top_level_not_a_commit() -> Result<(), String> {
    let repo = outer_repo(false, true, false)?;
    let check = repo.ripr(&["check", "--root", "crate", "--base", "HEAD"])?;
    assert!(
        !check.contains("--literal-pathspecs commit")
            && !check.contains("\n  ripr repair ")
            && !check.contains("could not be read")
            && check.contains("is not the exact Git top-level"),
        "a dirty standalone nested root names the top-level, not a commit:\n{check}"
    );
    Ok(())
}

/// The installed Git's `(major, minor)` from `git --version`.
fn git_version() -> Result<(u32, u32), String> {
    let output = Command::new("git")
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let version = text
        .split_whitespace()
        .nth(2)
        .ok_or_else(|| format!("unexpected git --version: {text:?}"))?;
    let mut parts = version.split('.').map(|part| part.parse::<u32>());
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => Ok((major, minor)),
        _ => Err(format!("unexpected git --version: {text:?}")),
    }
}

/// #16653: under the reftable ref backend `CHERRY_PICK_HEAD`,
/// `REVERT_HEAD` and `REBASE_HEAD` are refs inside the table, not files, so
/// the file probe cannot tell whether a pick or revert is in progress and
/// check and pilot print no path commit there. The control is the same
/// repository before migration, which prints the commit. Git before 2.46
/// cannot migrate a repository (`git refs migrate`), and 2.46 and 2.47
/// refuse one with reflogs; there the test checks only the control and says
/// so, and on 2.48 or later (the hosted runners) a failed migration fails
/// the test.
#[test]
fn a_reftable_repository_prints_no_path_commit() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let commit = "--literal-pathspecs commit -m \"<message>\" -- src/lib.rs";
    let control = repo.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        control.contains(commit),
        "control: the files backend prints the commit:\n{control}"
    );
    if let Err(error) = repo.git(&["refs", "migrate", "--ref-format=reftable"]) {
        let version = git_version()?;
        assert!(
            version < (2, 48),
            "git {version:?} must migrate to reftable: {error}"
        );
        eprintln!("git {version:?} cannot migrate to reftable; only the control ran");
        return Ok(());
    }
    assert_eq!(
        repo.git_stdout(&["rev-parse", "--show-ref-format"])?.trim(),
        "reftable",
        "precondition: the refs live in reftable"
    );
    let check = repo.ripr(&["check", "--base", "HEAD"])?;
    assert!(
        !check.contains("--literal-pathspecs commit")
            && check.contains(
                "no repair start offered: no commit ripr can print records your files as they are"
            ),
        "reftable: check prints no path commit:\n{check}"
    );
    let json = pilot_json(&repo)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "path_commit_unsafe", "{json}");
    assert!(
        premise["commit_prerequisite_command"].is_null()
            && json["next"]["repair_command"].is_null(),
        "reftable: pilot prints no commit and no start: {json}"
    );
    Ok(())
}

/// #16440 / #16570: a path commit cannot run under every Git operation.
/// Checked with git 2.43: during a merge or a cherry-pick Git refuses it
/// ("cannot do a partial commit during a merge"), and during a conflicted
/// revert it succeeds but clears `REVERT_HEAD`, ending the revert. With the
/// production change uncommitted and a staged conflict resolution in
/// `src/side.rs`, `ripr check` and `ripr pilot` print no commit and no start,
/// name the operation with its own continue and abort commands, offer `git
/// status` read-only, and leave the operation state and the staged
/// resolution untouched. Controls: an ordinary checkout and a rebase edit
/// stop (where Git records a path commit and keeps the rebase) still print
/// the commit.
#[test]
fn a_merge_cherry_pick_or_revert_in_progress_prints_no_path_commit() -> Result<(), String> {
    // Build the operation over a clean tree, then leave the production change
    // uncommitted beside it. `marker` is the state file the operation keeps.
    let build = |operation: &str| -> Result<(Repo, Option<&'static str>), String> {
        let repo = Repo::create_with_base_files(
            CONST_OLD,
            CONST_OLD,
            CONST_TEST,
            false,
            &[("src/side.rs", "pub fn side() -> u8 {\n    0\n}\n")],
        )?;
        let main = repo.git_stdout(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        let main = main.trim();
        let side = |text: &str, message: &str| -> Result<(), String> {
            repo.write(
                "src/side.rs",
                &format!("pub fn side() -> u8 {{\n    {text}\n}}\n"),
            )?;
            repo.git(&["commit", "-q", "--no-gpg-sign", "-am", message])
        };
        let resolve = || -> Result<(), String> {
            repo.write("src/side.rs", "pub fn side() -> u8 {\n    9\n}\n")?;
            repo.git(&["add", "src/side.rs"])
        };
        let marker = match operation {
            "merge" | "cherry-pick" => {
                repo.git(&["checkout", "-q", "-b", "other"])?;
                side("1", "other")?;
                repo.git(&["checkout", "-q", main])?;
                side("2", "main")?;
                let args: &[&str] = if operation == "merge" {
                    &["-c", "core.editor=true", "merge", "-q", "other"]
                } else {
                    &["cherry-pick", "other"]
                };
                if repo.git(args).is_ok() {
                    return Err(format!("{operation}: precondition, a conflict"));
                }
                resolve()?;
                Some(if operation == "merge" {
                    "MERGE_HEAD"
                } else {
                    "CHERRY_PICK_HEAD"
                })
            }
            "revert" => {
                side("1", "one")?;
                side("2", "two")?;
                if repo.git(&["revert", "--no-edit", "HEAD~1"]).is_ok() {
                    return Err("revert: precondition, a conflict".to_string());
                }
                resolve()?;
                Some("REVERT_HEAD")
            }
            "rebase edit stop" => {
                side("1", "one")?;
                repo.git(&[
                    "-c",
                    "sequence.editor=sed -i 1s/^pick/edit/",
                    "rebase",
                    "-q",
                    "-i",
                    "HEAD~1",
                ])?;
                assert!(
                    repo.0.join(".git/rebase-merge").exists(),
                    "precondition: the rebase stopped at the edit"
                );
                None
            }
            "rebase conflict stop" => {
                repo.git(&["checkout", "-q", "-b", "other"])?;
                side("1", "other")?;
                repo.git(&["checkout", "-q", main])?;
                side("2", "main")?;
                repo.git(&["checkout", "-q", "other"])?;
                if repo.git(&["rebase", main]).is_ok() {
                    return Err("rebase: precondition, a conflict".to_string());
                }
                assert!(
                    repo.0.join(".git/rebase-merge").exists(),
                    "precondition: the rebase stopped at the conflicted pick"
                );
                resolve()?;
                None
            }
            _ => None,
        };
        repo.write("src/lib.rs", CONST_NEW)?;
        Ok((repo, marker))
    };

    for operation in ["ordinary", "rebase edit stop", "rebase conflict stop"] {
        let (repo, _) = build(operation)?;
        let check = repo.ripr(&["check", "--base", "HEAD"])?;
        let pilot = human_pilot(&repo)?;
        for (surface, text) in [("check", &check), ("pilot", &pilot.terminal)] {
            assert!(
                text.contains("--literal-pathspecs commit -m \"<message>\" --")
                    && !text.contains("in progress ("),
                "{operation} control: {surface} keeps the commit step:\n{text}"
            );
        }
        if operation != "ordinary" {
            continue;
        }
        // Agent status re-checks pilot's recorded commit (#16409): a merge
        // begun after pilot recorded `commit_required` blocks the echo.
        let status_message = || -> Result<String, String> {
            let text = repo.ripr(&["agent", "status", "--root", ".", "--json"])?;
            let status: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("status json: {e}\n{text}"))?;
            assert!(status["next_command"].is_null(), "{status}");
            status["warnings"]
                .as_array()
                .and_then(|warnings| {
                    warnings
                        .iter()
                        .find(|warning| warning["kind"] == "pilot_repair_start_premise_withheld")
                })
                .and_then(|warning| warning["message"].as_str())
                .map(str::to_string)
                .ok_or_else(|| format!("a withheld-premise warning: {status}"))
        };
        let recorded = status_message()?;
        assert!(
            recorded.contains("--literal-pathspecs commit"),
            "control: status echoes the recorded commit: {recorded}"
        );
        let main = repo.git_stdout(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        repo.git(&["checkout", "-q", "-b", "other"])?;
        repo.write("src/side.rs", "pub fn side() -> u8 {\n    1\n}\n")?;
        repo.git(&[
            "commit",
            "-q",
            "--no-gpg-sign",
            "-m",
            "other",
            "--",
            "src/side.rs",
        ])?;
        repo.git(&["checkout", "-q", main.trim()])?;
        repo.write("src/side.rs", "pub fn side() -> u8 {\n    2\n}\n")?;
        repo.git(&[
            "commit",
            "-q",
            "--no-gpg-sign",
            "-m",
            "main",
            "--",
            "src/side.rs",
        ])?;
        if repo
            .git(&["-c", "core.editor=true", "merge", "-q", "other"])
            .is_ok()
        {
            return Err("status: precondition, a merge conflict".to_string());
        }
        repo.write("src/side.rs", "pub fn side() -> u8 {\n    9\n}\n")?;
        repo.git(&["add", "src/side.rs"])?;
        let merging = status_message()?;
        assert!(
            !merging.contains("--literal-pathspecs commit")
                && merging.contains("rerun `ripr pilot"),
            "status must not echo the commit during a merge: {merging}"
        );
    }

    for (operation, effect) in [
        (
            "merge",
            "a merge is in progress (Git refuses a commit naming files until it is finished); finish it with `git merge --continue` or abort it with `git merge --abort`",
        ),
        (
            "cherry-pick",
            "a cherry-pick is in progress (Git refuses a commit naming files until it is finished); finish it with `git cherry-pick --continue` or abort it with `git cherry-pick --abort`",
        ),
        (
            "revert",
            "a revert is in progress (a commit naming files would end the revert and drop its state); finish it with `git revert --continue` or abort it with `git revert --abort`",
        ),
    ] {
        let (repo, marker) = build(operation)?;
        let marker = marker.ok_or("an operation keeps a marker")?;
        let marker_path = repo.0.join(".git").join(marker);
        assert!(marker_path.exists(), "{operation}: precondition, {marker}");
        let resolution = repo.git_stdout(&["rev-parse", ":src/side.rs"])?;
        let inspect = format!("git -C {} status", repo.canonical_root()?);

        let check = repo.ripr(&["check", "--base", "HEAD"])?;
        let pilot = human_pilot(&repo)?;
        let json = pilot_json(&repo)?;
        for (surface, text) in [
            ("check", &check),
            ("pilot terminal", &pilot.terminal),
            ("pilot markdown", &pilot.markdown),
        ] {
            assert!(
                !text.contains("--literal-pathspecs commit")
                    && !text.contains("\n  ripr repair ")
                    && !text.contains("1. ripr agent repair"),
                "{operation}: {surface} prints no commit and no start:\n{text}"
            );
            assert!(
                text.contains(effect) && text.contains(&format!("`{inspect}`")),
                "{operation}: {surface} names the operation and `git status`:\n{text}"
            );
        }
        assert!(
            check.contains(&format!(
                "finish or abort the {operation} and rerun `ripr check`"
            )),
            "{operation}: check names its own rerun:\n{check}"
        );
        let premise = &json["next"]["repair_start_premise"];
        assert_eq!(
            premise["state"], "path_commit_unsafe",
            "{operation}: {json}"
        );
        assert!(
            json["next"]["repair_command"].is_null()
                && premise["commit_prerequisite_command"].is_null()
                && premise["inspect_command"] == serde_json::json!(inspect),
            "{operation}: JSON withholds the commit and the start: {json}"
        );
        assert!(
            marker_path.exists() && repo.git_stdout(&["rev-parse", ":src/side.rs"])? == resolution,
            "{operation}: the outputs leave {marker} and the staged resolution untouched"
        );
    }

    // `CHERRY_PICK_HEAD` beside a rebase state: Git refuses the path commit,
    // naming a rebase when it equals `REBASE_HEAD` ("cannot do a partial
    // commit during a rebase") and a cherry-pick otherwise. The cherry-pick
    // case is a real conflicted `git cherry-pick` run at a rebase edit stop.
    // Git 2.43 leaves no `CHERRY_PICK_HEAD` at its own conflicted rebase
    // picks, so the rebase-pick case sets it to `REBASE_HEAD` as older Git
    // does.
    for (case, name) in [
        ("cherry-pick during a rebase", "cherry-pick"),
        ("rebase pick", "rebase"),
    ] {
        let repo = Repo::create_with_base_files(
            CONST_OLD,
            CONST_OLD,
            CONST_TEST,
            false,
            &[("src/side.rs", "pub fn side() -> u8 {\n    0\n}\n")],
        )?;
        let main = repo.git_stdout(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        let side = |text: &str, message: &str| -> Result<(), String> {
            repo.write(
                "src/side.rs",
                &format!("pub fn side() -> u8 {{\n    {text}\n}}\n"),
            )?;
            repo.git(&["commit", "-q", "--no-gpg-sign", "-am", message])
        };
        repo.git(&["checkout", "-q", "-b", "other"])?;
        side("5", "other")?;
        repo.git(&["checkout", "-q", main.trim()])?;
        side("1", "one")?;
        repo.git(&[
            "-c",
            "sequence.editor=sed -i 1s/^pick/edit/",
            "rebase",
            "-q",
            "-i",
            "HEAD~1",
        ])?;
        if name == "cherry-pick" {
            if repo.git(&["cherry-pick", "other"]).is_ok() {
                return Err(format!("{case}: precondition, a cherry-pick conflict"));
            }
            repo.write("src/side.rs", "pub fn side() -> u8 {\n    9\n}\n")?;
            repo.git(&["add", "src/side.rs"])?;
        } else {
            let rebase_head = repo.git_stdout(&["rev-parse", "REBASE_HEAD"])?;
            repo.git(&["update-ref", "CHERRY_PICK_HEAD", rebase_head.trim()])?;
        }
        repo.write("src/lib.rs", CONST_NEW)?;
        let cherry = repo.git_stdout(&["rev-parse", "CHERRY_PICK_HEAD"])?;
        let rebase = repo.git_stdout(&["rev-parse", "REBASE_HEAD"])?;
        assert!(
            repo.0.join(".git/rebase-merge").exists() && (cherry == rebase) == (name == "rebase"),
            "{case}: precondition, the rebase state and the pick marker"
        );
        let effect = format!(
            "a {name} is in progress (Git refuses a commit naming files until it is finished); finish it with `git {name} --continue` or abort it with `git {name} --abort`"
        );
        let check = repo.ripr(&["check", "--base", "HEAD"])?;
        let pilot = human_pilot(&repo)?;
        let json = pilot_json(&repo)?;
        for (surface, text) in [("check", &check), ("pilot terminal", &pilot.terminal)] {
            assert!(
                !text.contains("--literal-pathspecs commit") && text.contains(&effect),
                "{case}: {surface} names the {name} and prints no commit:\n{text}"
            );
        }
        assert_eq!(
            json["next"]["repair_start_premise"]["state"], "path_commit_unsafe",
            "{case}: {json}"
        );
        assert!(json["next"]["repair_command"].is_null(), "{case}: {json}");
        // The commit the earlier classifier printed really is refused here.
        repo.write("src/lib.rs", &format!("{CONST_NEW}// edit\n"))?;
        let refused = repo.git(&["commit", "-q", "-m", "p", "--", "src/lib.rs"]);
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| e.contains(&format!("during a {name}"))),
            "{case}: Git refuses the path commit: {refused:?}"
        );
    }
    Ok(())
}

/// The `finding_routes[0].repair` object of a `ripr check --format json`
/// run. `text` is stdout followed by stderr; only the first JSON value is read.
fn json_repair_route(text: &str) -> Result<serde_json::Value, String> {
    let start = text
        .find('{')
        .ok_or_else(|| format!("no JSON document:\n{text}"))?;
    let document: serde_json::Value = serde_json::Deserializer::from_str(&text[start..])
        .into_iter()
        .next()
        .ok_or_else(|| format!("no JSON document:\n{text}"))?
        .map_err(|error| format!("unparseable JSON ({error}):\n{text}"))?;
    let routes = document["finding_routes"]
        .as_array()
        .ok_or_else(|| format!("finding_routes must be an array:\n{text}"))?;
    let [route] = routes.as_slice() else {
        return Err(format!("expected one finding route:\n{text}"));
    };
    route
        .get("repair")
        .cloned()
        .ok_or_else(|| format!("the finding route must carry a repair entry:\n{text}"))
}

/// A repository whose analyzed root is the `crate` subdirectory, with a
/// repository-level `src/lib.rs` outside it. The `CONST_OLD` -> `CONST_NEW`
/// change is committed when `commit_change` is set and left dirty otherwise;
/// the outside file is dirty in both cases.
fn outer_repo_with_subdir_root(commit_change: bool) -> Result<Repo, String> {
    outer_repo(commit_change, false, true)
}

/// The outer repository, with a repository-level Cargo package when
/// `top_manifest` is set (one that does not claim `crate`), and the
/// repository-level `src/lib.rs` left dirty when `dirty_sibling` is set.
fn outer_repo(
    commit_change: bool,
    top_manifest: bool,
    dirty_sibling: bool,
) -> Result<Repo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let outer = fixture_temp_dir().join(format!(
        "ripr-check-repair-agree-outer-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = Repo(outer);
    for dir in ["src", "crate/src", "crate/tests"] {
        std::fs::create_dir_all(repo.0.join(dir)).map_err(|e| e.to_string())?;
    }
    repo.write(".gitignore", "target/\n")?;
    repo.write("src/lib.rs", "pub fn outer() -> u8 {\n    1\n}\n")?;
    if top_manifest {
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
    }
    repo.write("crate/Cargo.toml", CARGO_TOML)?;
    repo.write("crate/src/lib.rs", CONST_OLD)?;
    repo.write("crate/tests/t.rs", CONST_TEST)?;
    repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
    repo.git(&["config", "user.email", "t@example.com"])?;
    repo.git(&["config", "user.name", "t"])?;
    repo.git(&["config", "commit.gpgSign", "false"])?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
    repo.write("crate/src/lib.rs", CONST_NEW)?;
    if commit_change {
        repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
    }
    if dirty_sibling {
        repo.write("src/lib.rs", "pub fn outer() -> u8 {\n    2\n}\n")?;
    }
    Ok(repo)
}

/// #15488: `ripr check --root <subdir>` withholds the seam start altogether
/// and names the Git top-level, because a repair attempt starts only there
/// (#15363) — the start (and its commit step) printed here before would
/// refuse at the before phase even after the commit. The dirty files inside
/// and outside the analyzed root no longer need a `../...` commit step on
/// this screen; the top-level check names them in its own route.
#[test]
fn subdir_check_withholds_the_seam_start_and_names_the_top_level() -> Result<(), String> {
    let repo = outer_repo_with_subdir_root(false)?;
    let check = repo.ripr(&["check", "--root", "crate", "--base", "HEAD"])?;
    assert!(
        !check.contains("\n  ripr repair ")
            && !check.contains("Commit your production change first")
            && check.contains("is not the exact Git top-level"),
        "a subdirectory check must offer no seam start and name the top-level:\n{check}"
    );
    // The start itself still refuses first, before writing anything.
    let (code, repair) = repo.ripr_status(&["repair", "--root", "crate"])?;
    assert!(
        code != Some(0) && repair.contains("is not the exact Git top-level"),
        "the start refuses the subdirectory root:\n{repair}"
    );
    assert!(
        !repo.0.join("crate/target/ripr/repair-attempts").exists(),
        "the refusal must take no attempt lock under the subdirectory root:\n{repair}"
    );
    let json = repo.ripr(&[
        "check", "--root", "crate", "--base", "HEAD", "--format", "json",
    ])?;
    // A withheld route offers no repair entry at all: no command, no step.
    // The error must be the specific missing-repair one, so malformed JSON
    // or a missing or multiple-route document fails here instead of passing.
    let error = match json_repair_route(&json) {
        Ok(_) => {
            return Err(format!(
                "a subdirectory route must carry no repair entry:\n{json}"
            ));
        }
        Err(error) => error,
    };
    assert!(
        error.starts_with("the finding route must carry a repair entry:"),
        "expected the missing-repair error, got: {error}"
    );
    Ok(())
}

/// #13636 (A): a committed-only run did not analyze the dirty file the start
/// refuses over, so the seam route prints no commit step vouching for it and
/// no runnable start; it is refused, as the gap route refuses the same state.
/// #15488 ordering: under a subdirectory root the finding's own refusal is
/// named first. The top-level gate applies only where a start would otherwise
/// be printed, so it does not rewrite this reason.
#[test]
fn committed_only_check_at_a_subdirectory_root_refuses_the_seam_route() -> Result<(), String> {
    let repo = outer_repo_with_subdir_root(true)?;
    let check = repo.ripr(&["check", "--root", "crate", "--base", "HEAD~1"])?;
    assert!(
        !check.contains("Commit your production change")
            && !check.contains("\n  ripr repair ")
            && check.contains("No strong assertion was detected"),
        "a committed-only run at a subdirectory root must refuse the seam route:\n{check}"
    );
    let json = repo.ripr(&[
        "check", "--root", "crate", "--base", "HEAD~1", "--format", "json",
    ])?;
    // A refused route offers no repair entry at all: no command, no commit step.
    let Err(error) = json_repair_route(&json) else {
        return Err(format!(
            "a refused seam route must carry no repair entry:\n{json}"
        ));
    };
    assert!(
        error.starts_with("the finding route must carry a repair entry"),
        "the JSON must still carry its one finding route: {error}"
    );
    Ok(())
}

const SHIPPING_OLD: &str = "pub fn shipping(weight: u32) -> u32 {\n    if weight > 20 {\n        15\n    } else {\n        5\n    }\n}\n";
const SHIPPING_NEW: &str = "pub fn shipping(weight: u32) -> u32 {\n    if weight > 25 {\n        15\n    } else {\n        5\n    }\n}\n";

/// The 16-hex spot id of the `ripr repair <id>` start a check screen offers.
fn offered_repair_id(check: &str) -> Option<String> {
    check.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("ripr repair ")?;
        let id = rest.split_whitespace().next()?;
        (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_string())
    })
}

/// #14084: a changed boundary whose only test calls the owner and asserts
/// nothing. The before phase withholds the seam (its propagation stage is
/// unknown), so check must not print a start for it and bare repair must not
/// list it as startable; both give the one plain reason, as a typed refusal.
#[test]
fn no_assertion_gap_is_not_offered_a_start_the_before_phase_refuses() -> Result<(), String> {
    let repo = Repo::create(
        SHIPPING_OLD,
        SHIPPING_NEW,
        "use ar::shipping;\n\n#[test]\nfn shipping_runs() {\n    let _ = shipping(30);\n}\n",
    )?;
    let reason = "it cannot tell from reading the code whether the changed value reaches a result a test can check";
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Changed behavior: weight > 25"),
        "the fixture must produce the boundary finding:\n{check}"
    );
    assert!(
        offered_repair_id(&check).is_none() && check.contains(reason),
        "check must name the reason instead of offering a start:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        repair.contains(reason) && repair.contains("refusal code=no_eligible_seam"),
        "bare repair must refuse with the same reason:\n{repair}"
    );
    // The item check names for the full gate's answer: a typed refusal, not
    // the before phase's exit 2.
    let id = check
        .split("run `ripr repair ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or_else(|| format!("check must name the item to ask the gate about:\n{check}"))?
        .to_string();
    let (code, named) = repo.ripr_status(&["repair", &id, "--root", "."])?;
    assert_eq!(
        code,
        Some(3),
        "a named item must refuse as a decision:\n{named}"
    );
    assert!(
        named.contains(reason)
            && named.contains("refusal code=seam_not_repair_eligible")
            && !named.contains("no workflow starts")
            && !named.contains("static limitation"),
        "the named refusal must be the shared gate's plain one:\n{named}"
    );
    Ok(())
}

/// Control for #14084: the same change under a test that reads the result
/// with a loose assertion is offered a start by check, and that exact
/// command starts.
#[test]
fn weak_assertion_gap_start_offered_by_check_starts() -> Result<(), String> {
    let repo = Repo::create(
        SHIPPING_OLD,
        SHIPPING_NEW,
        "use ar::shipping;\n\n#[test]\nfn shipping_is_positive() {\n    assert!(shipping(30) > 0);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    let id = offered_repair_id(&check)
        .ok_or_else(|| format!("check must offer a repair start:\n{check}"))?;
    let (code, started) = repo.ripr_status(&["repair", &id, "--root", "."])?;
    assert_eq!(code, Some(0), "the offered start must start:\n{started}");
    assert!(
        started.contains("Repair prepared for seam"),
        "the start must print its before-phase summary:\n{started}"
    );
    Ok(())
}

/// #16327: the canonical Rust gap id check labels as script-facing is the
/// same canonical gap identity the seam repair resolver already accepts.
/// `agent repair --gap-id` must route it instead of rejecting the id check
/// printed. The audit command carries no `--base`.
#[test]
fn rust_gap_id_printed_by_check_is_accepted_by_agent_repair_gap_id() -> Result<(), String> {
    let repo = Repo::create(
        SHIPPING_OLD,
        SHIPPING_NEW,
        "use ar::shipping;\n\n#[test]\nfn shipping_is_positive() {\n    assert!(shipping(30) > 0);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    let gap_id = check
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("Gap ID (for scripts): "))
        .ok_or_else(|| format!("check must print the Rust gap id:\n{check}"))?;
    assert!(
        gap_id.starts_with("gap:rust:"),
        "the printed script id must be the Rust canonical gap id:\n{check}"
    );
    let (code, started) = repo.ripr_status(&[
        "agent", "repair", "--gap-id", gap_id, "--root", ".", "--phase", "before",
    ])?;
    assert_eq!(
        code,
        Some(0),
        "the exact gap id check printed must start the repair:\n{started}"
    );
    assert!(
        started.contains("Repair prepared for seam"),
        "the Rust id must route into the existing seam repair before phase:\n{started}"
    );
    Ok(())
}

/// A Rust gap start that carries `--base` must not silently discard a base
/// Git cannot resolve: the comparison either feeds the seam admission check
/// or the start refuses before writing an attempt.
#[test]
fn rust_gap_id_repair_with_an_unresolvable_base_refuses_before_starting() -> Result<(), String> {
    let repo = Repo::create(
        SHIPPING_OLD,
        SHIPPING_NEW,
        "use ar::shipping;\n\n#[test]\nfn shipping_is_positive() {\n    assert!(shipping(30) > 0);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    let gap_id = check
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("Gap ID (for scripts): "))
        .ok_or_else(|| format!("check must print the Rust gap id:\n{check}"))?;
    let (code, refused) = repo.ripr_status(&[
        "agent",
        "repair",
        "--gap-id",
        gap_id,
        "--base",
        "missing-ref-16327",
        "--root",
        ".",
        "--phase",
        "before",
    ])?;
    assert_ne!(
        code,
        Some(0),
        "an unresolvable base must not start the repair:\n{refused}"
    );
    assert!(
        refused.contains("missing-ref-16327"),
        "the refusal must name the base that did not resolve:\n{refused}"
    );
    assert!(
        !refused.contains("Repair prepared for seam"),
        "the invalid base must refuse before the before phase starts:\n{refused}"
    );
    Ok(())
}

/// #14084: when check already reads the finding as unclear, its limitation
/// guidance is the whole story; the withheld seam adds no second advisory.
/// The comparison sits in parentheses, an operand shape the boundary reader
/// does not bind, so the finding stays unclear. (A plain
/// `member && total >= 120` is read by the guarded boundary rule, #13037,
/// which credits only rows that hold `member = true`.)
#[test]
fn unclear_finding_on_a_withheld_seam_adds_no_repair_advisory() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn discount(total: u32, member: bool) -> u32 {\n    if member && (total >= 100) {\n        total - 10\n    } else {\n        total\n    }\n}\n",
        "pub fn discount(total: u32, member: bool) -> u32 {\n    if member && (total >= 120) {\n        total - 10\n    } else {\n        total\n    }\n}\n",
        "use ar::discount;\n\n#[test]\nfn runs() {\n    let _ = discount(200, true);\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("Static exposure: unknown"),
        "the fixture must produce an unclear finding:\n{check}"
    );
    assert!(
        offered_repair_id(&check).is_none() && !check.contains("no repair start offered"),
        "an unclear finding must stay without a repair advisory:\n{check}"
    );
    let repair = refused_repair(&repo)?;
    assert!(
        repair.contains("whether the changed value reaches a result a test can check"),
        "bare repair still names why the spot cannot start:\n{repair}"
    );
    Ok(())
}

/// #14719: a compound predicate's gap id names its one comparison
/// (`s.len==1`), which the inner `s.len() > 1` seam on the same line also
/// mints. Repair by that id picks the most-specific seam instead of refusing
/// the id as naming several seams.
#[test]
fn compound_predicate_gap_id_names_one_seam() -> Result<(), String> {
    let repo = Repo::create(
        "pub fn f(s: &str) -> u32 {\n    if s.starts_with('-') {\n        1\n    } else {\n        0\n    }\n}\n",
        "pub fn f(s: &str) -> u32 {\n    if s.starts_with('-') && s.len() > 1 {\n        1\n    } else {\n        0\n    }\n}\n",
        "use ar::f;\n\n#[test]\nfn t() {\n    let _ = f(\"-v\");\n}\n",
    )?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    let id = "gap:rust:src/lib.rs:f:predicate_boundary:predicate:s.len==1";
    assert!(
        check.contains(id),
        "the predicate's gap id names the narrowed comparison:\n{check}"
    );
    let (_, repair) = repo.ripr_status(&["repair", id, "--root", "."])?;
    assert!(
        !repair.contains("item_names_several_seams") && repair.contains("names gap `"),
        "the gap id must resolve to one seam:\n{repair}"
    );
    let inner = seam_id_for_expression(&repo, "s.len() > 1")?;
    let outer = seam_id_for_expression(&repo, "s.starts_with('-') && s.len() > 1")?;
    assert_ne!(inner, outer, "the fixture must mint two distinct seams");
    assert!(
        repair.contains(&format!("names gap `{inner}`")) && !repair.contains(&format!("`{outer}`")),
        "repair must pick the inner comparison seam {inner}, not the enclosing {outer}:\n{repair}"
    );
    Ok(())
}

/// The seam id `ripr pilot` lists for the one seam whose changed expression is
/// exactly `expression`.
fn seam_id_for_expression(repo: &Repo, expression: &str) -> Result<String, String> {
    repo.ripr(&["pilot", "--root", "."])?;
    let text = std::fs::read_to_string(repo.0.join("target/ripr/pilot/agent-seam-packets.json"))
        .map_err(|e| e.to_string())?;
    let packets: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let ids: Vec<&str> = packets["packets"]
        .as_array()
        .ok_or("pilot packets must be an array")?
        .iter()
        .filter(|packet| packet["changed_expression"] == expression)
        .filter_map(|packet| packet["seam_id"].as_str())
        .collect();
    match ids.as_slice() {
        [id] => Ok((*id).to_string()),
        other => Err(format!(
            "expected one seam for `{expression}`, found {other:?}"
        )),
    }
}

/// #15278 item 3: the only test of `wscore::discount` lives in `app/tests`
/// and calls it directly. `ripr check` names that test, so `ripr pilot` must
/// not say no test reaches the changed code.
#[test]
fn pilot_credits_a_direct_call_from_a_test_in_another_package() -> Result<(), String> {
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_TOML),
            ("app/src/lib.rs", ""),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            (
                "app/tests/t.rs",
                "#[test]\nfn t1() {\n    assert!(wscore::discount(5) > 0);\n}\n",
            ),
        ],
        WS_NEW,
        false,
    )?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: weak") && check.contains("app/tests/t.rs:2 t1"),
        "precondition, check names the cross-package test on a weak gap:\n{check}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("wscore/src/lib.rs:2"),
        "precondition, pilot ranks the changed comparison:\n{pilot}"
    );
    assert!(
        !pilot.contains("ripr found no test that reaches this")
            && !pilot.contains("no test is seen calling"),
        "pilot must not say no test reaches code check sees t1 reach:\n{pilot}"
    );
    assert!(
        pilot.lines().any(|line| {
            line.contains("wscore/src/lib.rs:2") && line.contains("tests only loosely check this")
        }),
        "pilot relates t1 to the comparison as a reaching test:\n{pilot}"
    );
    Ok(())
}

/// The control: two free functions share the name, and the test calls the
/// one in its own package. Nothing says which `discount` a call reaches
/// across packages, so the other package's function stays unreached.
#[test]
fn pilot_keeps_the_package_guard_when_the_function_name_is_shared() -> Result<(), String> {
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_TOML),
            (
                "app/src/lib.rs",
                "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
            ),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            (
                "app/tests/t.rs",
                "#[test]\nfn t1() {\n    assert!(app::discount(5) > 0);\n}\n",
            ),
        ],
        WS_NEW,
        false,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.lines().any(|line| {
            line.contains("wscore/src/lib.rs:2")
                && line.contains("ripr found no test that reaches this")
        }),
        "the shared name keeps wscore's comparison unreached:\n{pilot}"
    );
    Ok(())
}

/// The same credit for a bare call bound by `use wscore::discount;`: the
/// import names the owner's crate, so the call settles on the owner.
#[test]
fn pilot_credits_a_bare_call_imported_from_the_owners_crate() -> Result<(), String> {
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_TOML),
            ("app/src/lib.rs", ""),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            (
                "app/tests/t.rs",
                "use wscore::discount;\n\n#[test]\nfn t1() {\n    assert!(discount(5) > 0);\n}\n",
            ),
        ],
        WS_NEW,
        true,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.lines().any(|line| {
            line.contains("wscore/src/lib.rs:2") && line.contains("tests only loosely check this")
        }),
        "pilot relates the imported bare call to the comparison:\n{pilot}"
    );
    Ok(())
}

/// `app` also depends on a registry crate `pricing`, and the test calls
/// `pricing::discount`. That call names another crate, so it cannot reach
/// `wscore::discount` and the package guard stands although the name is
/// unique in the workspace.
#[test]
fn pilot_keeps_the_package_guard_for_a_call_through_another_crate() -> Result<(), String> {
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_WITH_PRICING_TOML),
            ("app/src/lib.rs", ""),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            (
                "app/tests/t.rs",
                "#[test]\nfn t1() {\n    assert!(pricing::discount(5) > 0);\n}\n",
            ),
        ],
        WS_NEW,
        true,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert_comparison_unreached(&pilot)
}

/// `wscore::discount` is private, and the test imports `discount` from
/// `pricing`. The bare call is bound by that import, so it cannot reach the
/// private owner and the package guard stands.
#[test]
fn pilot_keeps_the_package_guard_for_a_bare_call_imported_from_another_crate() -> Result<(), String>
{
    let private_old = WS_OLD.replacen("pub fn discount", "fn discount", 1) + WS_TOTAL;
    let private_new = WS_NEW.replacen("pub fn discount", "fn discount", 1) + WS_TOTAL;
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_WITH_PRICING_TOML),
            ("app/src/lib.rs", ""),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", &private_old),
            (
                "app/tests/t.rs",
                "use pricing::discount;\n\n#[test]\nfn t1() {\n    assert!(discount(5) > 0);\n}\n",
            ),
        ],
        &private_new,
        true,
    )?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert_comparison_unreached(&pilot)
}

/// A closure that shadows the imported `discount` is what the bare call
/// runs, so the call cannot reach `wscore::discount`.
#[test]
fn pilot_keeps_the_package_guard_for_a_bare_call_shadowed_by_a_closure() -> Result<(), String> {
    let pilot = pilot_for_app_test(
        "use wscore::discount;\n\n#[test]\nfn t1() {\n    let discount = |price: u32| price + 1;\n    assert!(discount(5) > 0);\n}\n",
    )?;
    assert_comparison_unreached(&pilot)
}

/// A real call before a later shadowing closure still reaches the owner.
#[test]
fn pilot_credits_a_bare_call_made_before_a_later_shadow() -> Result<(), String> {
    let pilot = pilot_for_app_test(
        "use wscore::discount;\n\n#[test]\nfn t1() {\n    assert!(discount(5) > 0);\n    let discount = |price: u32| price + 1;\n    assert!(discount(6) > 0);\n}\n",
    )?;
    assert!(
        pilot.lines().any(|line| {
            line.contains("wscore/src/lib.rs:2") && line.contains("tests only loosely check this")
        }),
        "the call before the shadow reaches the comparison:\n{pilot}"
    );
    Ok(())
}

/// `stringify!` never evaluates its tokens, so an owner spelling inside it
/// lends nothing while the call that runs is `pricing::discount`.
#[test]
fn pilot_keeps_the_package_guard_for_an_owner_spelled_only_in_stringify() -> Result<(), String> {
    let pilot = pilot_for_app_test(
        "#[test]\nfn t1() {\n    assert!(pricing::discount(5) > 0);\n    let _ = stringify!(wscore::discount(5));\n}\n",
    )?;
    assert_comparison_unreached(&pilot)
}

/// `ripr pilot` over the `WS_*` workspace with `app` also depending on
/// `pricing`, `test` as `app/tests/t.rs`, and the change committed.
fn pilot_for_app_test(test: &str) -> Result<String, String> {
    let repo = Repo::create_workspace(
        &[
            ("Cargo.toml", WS_ROOT),
            ("app/Cargo.toml", WS_APP_WITH_PRICING_TOML),
            ("app/src/lib.rs", ""),
            ("wscore/Cargo.toml", WS_CORE_TOML),
            ("wscore/src/lib.rs", WS_OLD),
            ("app/tests/t.rs", test),
        ],
        WS_NEW,
        true,
    )?;
    repo.ripr(&["pilot", "--root", "."])
}

const WS_APP_WITH_PRICING_TOML: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../wscore\" }\npricing = \"1\"\n";
const WS_TOTAL: &str = "pub fn total(price: u32) -> u32 {\n    discount(price)\n}\n";

fn assert_comparison_unreached(pilot: &str) -> Result<(), String> {
    assert!(
        pilot.contains("wscore/src/lib.rs:2"),
        "precondition, pilot ranks the changed comparison:\n{pilot}"
    );
    assert!(
        pilot.lines().any(|line| {
            line.contains("wscore/src/lib.rs:2")
                && line.contains("ripr found no test that reaches this")
        }),
        "a call that cannot reach the owner leaves the comparison unreached:\n{pilot}"
    );
    Ok(())
}

/// #15278 item 4: a field change in a method no test calls. Pilot names the
/// method a test must call instead of describing oracles that never run it.
#[test]
fn pilot_names_the_method_a_test_must_call() -> Result<(), String> {
    const HEAD: &str = "pub struct Counter {\n    pub count: u32,\n}\n\nimpl Counter {\n    pub fn new() -> Self {\n        Counter { count: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count += STEP;\n    }\n}\n";
    let old = HEAD.replace("STEP", "1");
    let new = HEAD.replace("STEP", "2");
    let repo = Repo::create_uncommitted(
        &old,
        &new,
        "use ar::Counter;\n\n#[test]\nfn starts_at_zero() {\n    assert_eq!(Counter::new().count, 0);\n}\n",
    )?;
    let check = repo.ripr(&["check"])?;
    assert!(
        check.contains("Static exposure: no path"),
        "precondition, check finds no test path to the changed field:\n{check}"
    );
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("why it matters: no test is seen calling `bump`")
            && pilot.contains("test to add: one that calls `bump`"),
        "pilot must say a test has to call bump:\n{pilot}"
    );
    assert!(
        !pilot.contains("Strongest oracle") && !pilot.contains("has no test file to use"),
        "pilot must not describe oracles or a missing test file here:\n{pilot}"
    );
    Ok(())
}

/// #16381: pilot sees the same dirty production premise the before phase
/// refuses ("commit first ... Nothing was started"), so its ordered list names
/// the commit before the repair start, in the terminal and the saved Markdown
/// summary alike. Staged and unstaged tracked production edits both hold the
/// premise; a committed change does not. A dirty selected test file holds
/// the start too (#16519), and its commit is named as a change.
#[test]
fn pilot_names_the_commit_step_before_a_repair_start_that_would_refuse() -> Result<(), String> {
    const COMMIT: &str = "--literal-pathspecs commit -m \"<message>\" -- src/lib.rs";
    fn pilot_md(repo: &Repo) -> Result<String, String> {
        std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.md"))
            .map_err(|e| e.to_string())
    }

    // Committed control: the repair start is step 1, with no commit step.
    let committed = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let pilot = committed.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("Next, in order:\n  1. ripr agent repair --root "),
        "precondition, a committed change starts the repair first:\n{pilot}"
    );
    assert!(
        !pilot.contains(COMMIT),
        "no commit step when committed:\n{pilot}"
    );
    let markdown = pilot_md(&committed)?;
    assert!(
        markdown.contains("ripr agent repair --root ") && !markdown.contains(COMMIT),
        "the committed Markdown summary names no commit step:\n{markdown}"
    );

    let unstaged = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let staged = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    staged.git(&["add", "src/lib.rs"])?;
    for (state, repo) in [("unstaged", &unstaged), ("staged", &staged)] {
        let pilot = repo.ripr(&["pilot", "--root", "."])?;
        let heading_at = pilot
            .find("Next, in order:\n")
            .ok_or_else(|| format!("{state}: pilot must keep its ordered list:\n{pilot}"))?;
        let next = &pilot[heading_at..];
        let commit_at = next
            .find(&format!("{COMMIT}\n"))
            .ok_or_else(|| format!("{state}: the ordered list must name the commit:\n{pilot}"))?;
        let start_at = next
            .find("  1. ripr agent repair --root ")
            .ok_or_else(|| format!("{state}: pilot must still name the repair start:\n{pilot}"))?;
        assert!(
            commit_at < start_at,
            "{state}: the commit step must come before the repair start:\n{pilot}"
        );
        // No runnable repair command anywhere on the screen precedes a commit
        // step, including the top recommendation's own `repair this gap` line.
        let first_commit = pilot.find(COMMIT).unwrap_or(usize::MAX);
        let first_start = pilot.find("ripr agent repair --root").unwrap_or(0);
        assert!(
            first_commit < first_start,
            "{state}: a repair command must not precede the commit step:\n{pilot}"
        );
        let markdown = pilot_md(repo)?;
        let md_commit = markdown.find(&format!("{COMMIT}\n")).ok_or_else(|| {
            format!("{state}: the Markdown must name the commit step:\n{markdown}")
        })?;
        let md_start = markdown.find("ripr agent repair --root ").ok_or_else(|| {
            format!("{state}: the Markdown must name the repair start:\n{markdown}")
        })?;
        assert!(
            md_commit < md_start,
            "{state}: the Markdown commit step must come first:\n{markdown}"
        );
        // The commit step is the reason the printed start refuses today.
        let start = next[start_at + "  1. ".len()..]
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        let args: Vec<&str> = start.split_whitespace().skip(1).collect();
        let (code, repair) = repo.ripr_status(&args)?;
        assert_eq!(code, Some(2), "{state}: the start must refuse:\n{repair}");
        assert!(
            repair.contains("ripr repair needs your source changes committed first"),
            "{state}: the start must refuse for the dirty premise:\n{repair}"
        );
        let (commit_root, commit_files) = printed_commit(next)?;
        assert_eq!(
            commit_root,
            repo.canonical_root()?,
            "{state}: the commit runs at the analyzed root:\n{pilot}"
        );
        assert_eq!(
            commit_files,
            refused_uncommitted(&repair)?,
            "{state}: the commit names exactly the files the start refuses over:\n{pilot}\n{repair}"
        );
        if state == "unstaged" {
            // Run the printed commit, then the printed start: it starts.
            run_printed_commit(repo, &commit_root, &commit_files)?;
            let (code, started) = repo.ripr_status(&args)?;
            assert_eq!(
                code,
                Some(0),
                "{state}: after the printed commit the start must start:\n{started}"
            );
            assert!(
                !started.contains("Nothing was started"),
                "{state}: the start must not refuse after the commit:\n{started}"
            );
        }
    }

    // #16519: the dirty-premise refusal allows a test file inside the
    // packet's surface, but the start still refuses the selected test file
    // while it differs from HEAD (#15265). Pilot names its commit as a
    // change, and after that commit the printed start begins.
    let test_dirty = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    test_dirty.write("tests/t.rs", &format!("{CONST_TEST}\n// still editing\n"))?;
    let pilot = test_dirty.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("Before step 1, commit your change (")
            && !pilot.contains("production change"),
        "a dirty selected test file adds its commit step:\n{pilot}"
    );
    let (commit_root, commit_files) = printed_commit(&pilot)?;
    assert_eq!(commit_files, vec!["tests/t.rs".to_string()], "{pilot}");
    assert!(
        pilot_md(&test_dirty)?.contains("--literal-pathspecs commit"),
        "the Markdown names the same commit step"
    );
    let start = pilot
        .split_once("\n  1. ")
        .and_then(|(_, rest)| rest.lines().next())
        .ok_or_else(|| format!("pilot prints the start:\n{pilot}"))?;
    let args: Vec<&str> = start.split_whitespace().skip(1).collect();
    let (code, refused) = test_dirty.ripr_status(&args)?;
    assert_eq!(code, Some(2), "the start refuses today:\n{refused}");
    run_printed_commit(&test_dirty, &commit_root, &commit_files)?;
    let (code, started) = test_dirty.ripr_status(&args)?;
    assert_eq!(code, Some(0), "after the commit it begins:\n{started}");
    Ok(())
}

/// #16408: the commit step pilot and check print before a repair start names
/// every dirty file the start then refuses over, so running it and then the
/// printed start begins the repair. A deleted tracked file (repros a, b) and a
/// dirty file carrying an inline `#[cfg(test)]` module that is not this
/// seam's target (repro e3) hold the premise as any dirty production file
/// does; a committed tree with the same files prints no commit step.
#[test]
fn commit_step_names_deleted_and_inline_test_files_the_start_refuses_over() -> Result<(), String> {
    const OTHER: &str = "pub fn other() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn other_is_one() {\n        assert_eq!(super::other(), 1);\n    }\n}\n";
    const PLAIN: &str = "pub fn plain() -> u32 {\n    2\n}\n";
    const OLD: &str = "pub fn old() -> u32 {\n    3\n}\n";
    let base = [
        ("src/old.rs", OLD),
        ("src/other.rs", OTHER),
        ("src/plain.rs", PLAIN),
    ];
    // The crate declares the two edited files: an edited file no `mod` reaches
    // whose own `mod tests` has unknown gating withholds the owner's
    // propagation (#15198), so check would print no start to compare.
    let declared = |source: &str| format!("pub mod other;\npub mod plain;\n{source}");
    let create = |commit_change: bool| {
        Repo::create_with_base_files(
            &declared(CONST_OLD),
            &declared(CONST_NEW),
            CONST_TEST,
            commit_change,
            &base,
        )
    };

    // Clean control: the same files, all committed, print no commit step.
    let clean = create(true)?;
    let pilot = clean.ripr(&["pilot", "--root", "."])?;
    assert!(
        pilot.contains("Next, in order:\n  1. ripr agent repair --root ")
            && !pilot.contains("--literal-pathspecs commit"),
        "precondition, a committed tree starts the repair first:\n{pilot}"
    );
    let check = clean.ripr(&["check"])?;
    assert!(
        !check.contains("--literal-pathspecs commit"),
        "a committed tree's check prints no commit step:\n{check}"
    );

    // (a) a deleted file plus the uncommitted lib.rs change.
    let deleted_and_edited = create(false)?;
    std::fs::remove_file(deleted_and_edited.0.join("src/old.rs")).map_err(|e| e.to_string())?;
    // (b) only a deleted file.
    let deleted_only = create(true)?;
    std::fs::remove_file(deleted_only.0.join("src/old.rs")).map_err(|e| e.to_string())?;
    // (e3) a dirty inline-test file that is not the target, plus a dirty
    // plain production file.
    let inline_and_plain = create(true)?;
    inline_and_plain.write("src/other.rs", &format!("{OTHER}// edited\n"))?;
    inline_and_plain.write("src/plain.rs", &format!("{PLAIN}// edited\n"))?;
    // (e3 + lib) the same beside the uncommitted lib.rs change, so check
    // prints its start too.
    let inline_plain_and_edited = create(false)?;
    inline_plain_and_edited.write("src/other.rs", &format!("{OTHER}// edited\n"))?;
    inline_plain_and_edited.write("src/plain.rs", &format!("{PLAIN}// edited\n"))?;

    for (case, repo, expected) in [
        ("a", &deleted_and_edited, vec!["src/lib.rs", "src/old.rs"]),
        ("b", &deleted_only, vec!["src/old.rs"]),
        (
            "e3",
            &inline_and_plain,
            vec!["src/other.rs", "src/plain.rs"],
        ),
        (
            "e3+lib",
            &inline_plain_and_edited,
            vec!["src/lib.rs", "src/other.rs", "src/plain.rs"],
        ),
    ] {
        let pilot = repo.ripr(&["pilot", "--root", "."])?;
        let heading_at = pilot
            .find("Next, in order:\n")
            .ok_or_else(|| format!("{case}: pilot must keep its ordered list:\n{pilot}"))?;
        let next = &pilot[heading_at..];
        let start_at = next
            .find("  1. ripr agent repair --root ")
            .ok_or_else(|| format!("{case}: pilot must name the repair start:\n{pilot}"))?;
        let start = next[start_at + "  1. ".len()..]
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        let args: Vec<&str> = start.split_whitespace().skip(1).collect();

        // The printed start refuses today, naming dirty files (its early
        // preflight may name only part of the set; the late check names the
        // rest after a partial commit).
        let (code, repair) = repo.ripr_status(&args)?;
        assert_eq!(code, Some(2), "{case}: the start must refuse:\n{repair}");
        let refused = refused_uncommitted(&repair)?;

        // Pilot's commit step names every dirty file the start refuses over,
        // before the start.
        let (commit_root, pilot_files) = printed_commit(next)?;
        let mut sorted = pilot_files.clone();
        sorted.sort();
        assert_eq!(
            sorted, expected,
            "{case}: pilot's commit names every dirty file the start refuses over:\n{pilot}\n{repair}"
        );
        assert!(
            refused.iter().all(|file| sorted.contains(file)),
            "{case}: pilot's commit covers the start's refusal:\n{pilot}\n{repair}"
        );
        let commit_at = next
            .find(" --literal-pathspecs commit -m")
            .unwrap_or(usize::MAX);
        assert!(
            commit_at < start_at,
            "{case}: the commit step comes before the start:\n{pilot}"
        );

        // `ripr check` prints the same commit set before any seam start it
        // prints. Check analyzes the working-tree diff, so with the lib.rs
        // change committed (b, e3) it has no finding and prints no start at
        // all, which cannot refuse; a and e3+lib keep check's commit step on
        // the deleted and the inline-test paths.
        let check = repo.ripr(&["check"])?;
        if check.contains("ripr repair ") || check.contains("--seam-id") {
            let (_, check_files) = printed_commit(&check)?;
            let mut check_sorted = check_files;
            check_sorted.sort();
            assert_eq!(
                check_sorted, expected,
                "{case}: check's commit names every dirty file the start refuses over:\n{check}"
            );
        } else {
            assert!(
                case == "b" || case == "e3",
                "{case}: check must print the seam start:\n{check}"
            );
        }

        // Running the printed commit clears the dirty premise.
        run_printed_commit(repo, &commit_root, &pilot_files)?;
        let (code, started) = repo.ripr_status(&args)?;
        assert!(
            !started.contains("ripr repair needs your source changes committed first"),
            "{case}: after the printed commit the start must not refuse the premise:\n{started}"
        );
        assert_eq!(
            code,
            Some(0),
            "{case}: after the printed commit the start must start:\n{started}"
        );
    }
    Ok(())
}

/// A root path in the printed spelling: a Windows verbatim prefix (`\\?\`
/// or `\\?\UNC\`) folded and `\` separators as `/`, so a comparison holds
/// on every host.
fn printed_root(path: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .unwrap_or_else(|| path.strip_prefix(r"\\?\").unwrap_or(path).to_string());
    path.replace('\\', "/")
}

/// The `git -C <root> --literal-pathspecs commit -m "<message>" -- <files>`
/// step a pilot screen prints: its `-C` value and its file list, in order.
/// A root the printer quotes (`'...'`, or `"..."` on Windows, as a temporary
/// base with a space is) is read as one word without its quotes; the file
/// names these tests use need no quoting, so they split on whitespace. The
/// root is returned in the [`printed_root`] spelling.
fn printed_commit(screen: &str) -> Result<(String, Vec<String>), String> {
    let line = screen
        .lines()
        .find(|line| line.contains(" --literal-pathspecs commit -m \"<message>\" -- "))
        .ok_or_else(|| format!("the screen prints no commit step:\n{screen}"))?;
    let (head, files) = line
        .split_once(" --literal-pathspecs commit -m \"<message>\" -- ")
        .ok_or_else(|| format!("the commit step names no files: {line}"))?;
    let root = head
        .split_once("git -C ")
        .and_then(|(_, rest)| match rest.chars().next() {
            Some(quote @ ('\'' | '"')) => rest[1..].split_once(quote).map(|(root, _)| root),
            _ => rest.split_whitespace().next(),
        })
        .ok_or_else(|| format!("the commit step names no -C root: {line}"))?;
    Ok((
        printed_root(root),
        files.split_whitespace().map(str::to_string).collect(),
    ))
}

/// `printed_commit` reads a quoted root with a space as one word, and an
/// unquoted root as before (the control).
#[test]
fn printed_commit_reads_a_quoted_root_whole() -> Result<(), String> {
    let step = |root: &str| {
        format!(
            "  git -C {root} --literal-pathspecs commit -m \"<message>\" -- src/lib.rs src/extra.rs"
        )
    };
    let files = vec!["src/lib.rs".to_string(), "src/extra.rs".to_string()];
    assert_eq!(
        printed_commit(&step("/tmp/plain-root"))?,
        (printed_root("/tmp/plain-root"), files.clone())
    );
    assert_eq!(
        printed_commit(&step("'/tmp/with space/root'"))?,
        (printed_root("/tmp/with space/root"), files.clone())
    );
    assert_eq!(
        printed_commit(&step("\"/tmp/double quoted/root\""))?,
        (printed_root("/tmp/double quoted/root"), files)
    );
    Ok(())
}

/// The exact `Uncommitted:` file list of a dirty-premise refusal.
fn refused_uncommitted(refusal: &str) -> Result<Vec<String>, String> {
    refusal
        .split_once("Uncommitted: ")
        .and_then(|(_, rest)| rest.split_once(". Commit them"))
        .map(|(files, _)| files.split(", ").map(str::to_string).collect())
        .ok_or_else(|| format!("not a dirty-premise refusal:\n{refusal}"))
}

/// Run the printed commit step's exact command (`-C` root and files) in
/// `repo`, with a concrete message in place of `<message>`.
fn run_printed_commit(repo: &Repo, root: &str, files: &[String]) -> Result<(), String> {
    let mut args = vec![
        "-C",
        root,
        "--literal-pathspecs",
        "commit",
        "-q",
        "--no-gpg-sign",
        "-m",
        "commit first",
        "--",
    ];
    args.extend(files.iter().map(String::as_str));
    repo.git(&args)
}

/// The pilot screen withholds the repair start behind a prerequisite it
/// cannot print as one copyable command: no commit step and no runnable
/// `ripr agent repair` start, in the terminal or the saved Markdown summary.
fn assert_no_copyable_commit_or_start(case: &str, pilot: &str, markdown: &str) {
    for (surface, text) in [("terminal", pilot), ("markdown", markdown)] {
        assert!(
            !text.contains("--literal-pathspecs commit"),
            "{case}: the {surface} must print no copyable commit step:\n{text}"
        );
    }
    assert!(
        !pilot.contains("repair this gap: ripr agent repair")
            && !pilot.contains("1. ripr agent repair"),
        "{case}: the terminal must not present the start as runnable:\n{pilot}"
    );
    assert!(
        !markdown.contains("ripr agent repair --root"),
        "{case}: the Markdown must not present the start as runnable:\n{markdown}"
    );
}

/// #16381 review: at a subdirectory `--root` the repair start refuses at the
/// before phase ("not the exact Git top-level") whatever is committed, so
/// pilot prints neither a commit step (which would name `../...` paths outside
/// the analyzed root) nor a start that looks runnable after it; it names the
/// top-level with `ripr check`'s own subdirectory disclosure. Covered with a
/// dirty sibling outside the root only, with dirty files on both sides, and
/// with both sides dirty at a nested Cargo project the enclosing package does
/// not claim (check's top-level gate keeps that root, but the attempt still
/// refuses it, so a commit of the in-root file alone would not be enough).
/// The same standalone project with only the in-root file dirty, where no
/// `../` path exists, is withheld too: the attempt refuses that root whatever
/// is committed, so the in-root commit step would not clear it. A clean plain
/// subdirectory root is withheld as `ripr check` withholds it.
#[test]
fn pilot_at_a_subdirectory_root_prints_no_commit_step_and_no_runnable_start() -> Result<(), String>
{
    for (case, commit_change, top_manifest, dirty_sibling) in [
        ("sibling only", true, false, true),
        ("mixed", false, false, true),
        ("mixed, standalone nested project", false, true, true),
        ("clean, plain subdirectory", true, false, false),
        (
            "in-root only, standalone nested project",
            false,
            true,
            false,
        ),
    ] {
        let repo = outer_repo(commit_change, top_manifest, dirty_sibling)?;
        let pilot = repo.ripr(&["pilot", "--root", "crate"])?;
        let markdown =
            std::fs::read_to_string(repo.0.join("crate/target/ripr/pilot/pilot-summary.md"))
                .map_err(|e| format!("{case}: {e}\n{pilot}"))?;
        assert!(
            pilot.contains("gap "),
            "{case}: precondition, pilot ranks the crate's gap:\n{pilot}"
        );
        assert_no_copyable_commit_or_start(case, &pilot, &markdown);
        for (surface, text) in [("terminal", &pilot), ("markdown", &markdown)] {
            assert!(
                text.contains("repair start offered: this root is not the exact Git top-level"),
                "{case}: the {surface} must name check's subdirectory disclosure:\n{text}"
            );
        }
        // The withheld start is one the before phase refuses here, and no
        // commit clears that: with every file committed it still refuses
        // over the root (a nested project's start names the dirty premise
        // first, so the commit-both rerun is what pins the root refusal).
        let (code, repair) = repo.ripr_status(&["repair", "--root", "crate"])?;
        assert!(
            code != Some(0)
                && (repair.contains("is not the exact Git top-level")
                    || repair.contains("ripr repair needs your source changes committed first")),
            "{case}: the start refuses as pilot found it:\n{repair}"
        );
        repo.git(&[
            "commit",
            "-q",
            "--no-gpg-sign",
            "--allow-empty",
            "-am",
            "commit every file",
        ])?;
        let (code, repair) = repo.ripr_status(&["repair", "--root", "crate"])?;
        assert!(
            code != Some(0) && repair.contains("is not the exact Git top-level"),
            "{case}: after committing every file the start still refuses the root:\n{repair}"
        );
    }
    Ok(())
}

/// #16381 review: the inline test module the repair edits lives in a dirty
/// production file the preflight skips (it carries `#[cfg(test)]`), while
/// another dirty production file holds the premise. Pilot's one commit step
/// names both, once each, and running it lets the printed start start.
#[test]
fn pilot_commit_step_merges_the_dirty_inline_target() -> Result<(), String> {
    const INLINE_OLD: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty > limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    const INLINE_NEW: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty >= limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    let repo = Repo::create_uncommitted(INLINE_OLD, INLINE_NEW, "#[test]\nfn unrelated() {}\n")?;
    repo.git(&["rm", "-q", "tests/t.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "inline tests only"])?;
    repo.write("src/extra.rs", "pub fn extra() -> u8 {\n    1\n}\n")?;
    repo.git(&["add", "src/extra.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "extra"])?;
    repo.write("src/extra.rs", "pub fn extra() -> u8 {\n    2\n}\n")?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    let next = pilot
        .split_once("Next, in order:\n")
        .map(|(_, next)| next)
        .ok_or_else(|| format!("pilot must keep its ordered list:\n{pilot}"))?;
    let (commit_root, commit_files) = printed_commit(next)?;
    assert_eq!(
        commit_root,
        repo.canonical_root()?,
        "the commit runs at the analyzed root:\n{pilot}"
    );
    assert_eq!(
        commit_files,
        ["src/extra.rs", "src/lib.rs"],
        "one commit names the premise file and the inline target, once each:\n{pilot}"
    );
    assert!(
        !next.contains("has uncommitted edits, commit or stash them"),
        "the commit step replaces the inline-target line:\n{pilot}"
    );
    let start_at = next
        .find("  1. ripr agent repair --root ")
        .ok_or_else(|| format!("pilot must name the repair start:\n{pilot}"))?;
    let args: Vec<String> = next[start_at + "  1. ".len()..]
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .skip(1)
        .map(str::to_string)
        .collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_printed_commit(&repo, &commit_root, &commit_files)?;
    let (code, started) = repo.ripr_status(&args)?;
    assert_eq!(
        code,
        Some(0),
        "after the printed commit the start must start:\n{started}"
    );
    Ok(())
}

/// #16381 review: a commit step whose file name needs quoting the PowerShell
/// console reads differently prints its PowerShell form beside it on the
/// terminal, as the repair start does.
#[cfg(unix)]
#[test]
fn pilot_commit_step_prints_its_powershell_form_when_quoting_differs() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    repo.write("src/o'brien.rs", "pub fn extra() -> u8 {\n    1\n}\n")?;
    repo.git(&["add", "src/o'brien.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "extra"])?;
    repo.write("src/o'brien.rs", "pub fn extra() -> u8 {\n    2\n}\n")?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    let next = pilot
        .split_once("Next, in order:\n")
        .map(|(_, next)| next)
        .ok_or_else(|| format!("pilot must keep its ordered list:\n{pilot}"))?;
    let mut lines = next.lines();
    let commit_at = lines
        .position(|line| line.contains("--literal-pathspecs commit -m \"<message>\" -- "))
        .ok_or_else(|| format!("precondition, pilot prints the commit step:\n{pilot}"))?;
    let commit = next.lines().nth(commit_at).unwrap_or_default();
    assert!(
        commit.contains(r"'src/o'\''brien.rs'"),
        "precondition, the Bash form quotes the apostrophe:\n{pilot}"
    );
    let form = next.lines().nth(commit_at + 1).unwrap_or_default();
    assert!(
        form.trim_start().starts_with("(PowerShell) ") && form.contains("o''brien.rs"),
        "the commit step's PowerShell form follows it:\n{pilot}"
    );
    Ok(())
}

/// #16381 review: a dirty production file whose name holds a line break would
/// print a commit spanning lines that could close the Markdown command fence.
/// Pilot and check withhold the start with the unreadable-premise advisory
/// rather than offer it without the commit it needs.
#[cfg(unix)]
#[test]
fn a_file_name_with_a_line_break_withholds_the_start_on_pilot_and_check() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let name = "src/x\n```\necho forged\n.rs";
    repo.write(name, "pub fn extra() -> u8 {\n    1\n}\n")?;
    repo.git(&["add", "--", name])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "extra"])?;
    repo.write(name, "pub fn extra() -> u8 {\n    2\n}\n")?;
    let pilot = repo.ripr(&["pilot", "--root", "."])?;
    let markdown = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.md"))
        .map_err(|e| format!("{e}\n{pilot}"))?;
    assert!(
        pilot.contains("gap "),
        "precondition, pilot ranks the gap:\n{pilot}"
    );
    let check = repo.ripr(&["check", "--root", "."])?;
    // #16455: check still names the file, escaped onto its limitation line.
    assert!(
        check
            .lines()
            .any(|line| line.trim_start().starts_with("Limitation: ")
                && line.contains("; file: src/x\\n```\\necho forged\\n.rs;")),
        "check must name the file escaped on its limitation line:\n{check}"
    );
    for (surface, text) in [
        ("pilot terminal", &pilot),
        ("pilot markdown", &markdown),
        ("check", &check),
    ] {
        assert!(
            !text.contains("--literal-pathspecs commit"),
            "the {surface} must print no commit step:\n{text}"
        );
        // Check's limitation prose escapes the name onto one line (#16455).
        assert!(
            !text.lines().any(|line| line.trim() == "echo forged"),
            "the {surface} must not show the name's tail as a command line:\n{text}"
        );
        // Fail closed: the start would refuse this dirty premise, so it is
        // withheld with the unreadable-premise advisory, not offered bare.
        assert!(
            text.contains("could not validate the prerequisites for the repair start"),
            "the {surface} must withhold the start with check's advisory:\n{text}"
        );
        assert!(
            !text.contains("--phase before"),
            "the {surface} must not offer the start without its commit:\n{text}"
        );
    }
    Ok(())
}

/// #16477 review: limitation text built by the shared path listing (here the
/// EOL-only churn disclosure) must also keep a line-break name on one line.
#[cfg(unix)]
#[test]
fn a_line_break_name_in_a_listed_limitation_stays_on_one_check_line() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let name = "src/x\n```\necho forged\n.rs";
    repo.write(name, "pub fn extra() -> u8 {\n    1\n}\n")?;
    repo.git(&["add", "--", name])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "extra"])?;
    repo.write(name, "pub fn extra() -> u8 {\r\n    1\r\n}\r\n")?;
    let check = repo.ripr(&["check", "--root", "."])?;
    assert!(
        check
            .lines()
            .any(|line| line.contains("changed only in line endings")
                && line.contains("src/x\\n```\\necho forged\\n.rs")),
        "check must name the EOL-only file escaped on its limitation line:\n{check}"
    );
    assert!(
        !check.lines().any(|line| line.trim() == "echo forged"),
        "check must not show the name's tail as its own line:\n{check}"
    );
    Ok(())
}

/// #16477 review: the unanalyzed-language listing builds its own path list and
/// must keep a line-break name on one line too.
#[cfg(unix)]
#[test]
fn a_line_break_name_in_an_unanalyzed_language_listing_stays_on_one_check_line()
-> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let name = "src/y\n```\necho forged\n.go";
    repo.write(name, "package y\n")?;
    repo.git(&["add", "--", name])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "go"])?;
    repo.write(name, "package y\n\nfunc Z() {}\n")?;
    let check = repo.ripr(&["check", "--root", "."])?;
    assert!(
        check
            .lines()
            .any(|line| line.contains("src/y\\n```\\necho forged\\n.go")),
        "check must name the unanalyzed Go file escaped on one line:\n{check}"
    );
    assert!(
        !check.lines().any(|line| line.trim() == "echo forged"),
        "check must not show the name's tail as its own line:\n{check}"
    );
    Ok(())
}

/// `ripr pilot --root . --format json`'s stdout, and the `pilot-summary.json`
/// that same run saved, which must be byte-identical.
fn pilot_json(repo: &Repo) -> Result<serde_json::Value, String> {
    let output = repo.ripr_output(
        &["pilot", "--root", ".", "--format", "json", "--quiet"],
        &[],
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.code() != Some(0) {
        return Err(format!(
            "pilot --format json failed: {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let saved = std::fs::read_to_string(repo.0.join("target/ripr/pilot/pilot-summary.json"))
        .map_err(|e| e.to_string())?;
    assert_eq!(
        stdout, saved,
        "JSON stdout and the saved pilot-summary.json must be the same document"
    );
    serde_json::from_str(&stdout).map_err(|e| format!("{e}\n{stdout}"))
}

/// One human pilot run's terminal, saved Markdown and saved JSON.
struct HumanPilot {
    terminal: String,
    markdown: String,
    json: serde_json::Value,
}

fn human_pilot(repo: &Repo) -> Result<HumanPilot, String> {
    let terminal = repo.ripr(&["pilot", "--root", "."])?;
    let read = |name: &str| {
        std::fs::read_to_string(repo.0.join("target/ripr/pilot").join(name))
            .map_err(|e| format!("{name}: {e}\n{terminal}"))
    };
    let markdown = read("pilot-summary.md")?;
    let json = serde_json::from_str(&read("pilot-summary.json")?).map_err(|e| e.to_string())?;
    Ok(HumanPilot {
        terminal,
        markdown,
        json,
    })
}

/// The terminal's step-1 repair start, when it prints one.
fn printed_start(terminal: &str) -> Option<String> {
    terminal
        .split_once("\n  1. ripr agent repair ")
        .and_then(|(_, rest)| rest.lines().next())
        .map(|rest| format!("ripr agent repair {rest}"))
}

/// #16409: `pilot-summary.json` (JSON stdout and the saved file alike) reads
/// the repair start's dirty premise from the same observation the terminal
/// and the Markdown summary print. A start known to refuse is withheld from
/// `next.repair_command`, and `next.repair_start_premise` names the state, the
/// files, the shared commit and the withheld start; a clean premise keeps the
/// start, and a premise that could not be read is never called clean.
#[test]
fn pilot_json_withholds_a_repair_start_its_premise_refuses() -> Result<(), String> {
    const INLINE_OLD: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty > limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    const INLINE_NEW: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty >= limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";

    let clean = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    // #16519: the preflight defers these files to the start's exact surface
    // check, which refuses each until it is committed: the selected test
    // file, a test file outside the packet's surface, a file too large to
    // sniff, and a symlink.
    let tests_only = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    tests_only.write("tests/t.rs", &format!("{CONST_TEST}\n// still editing\n"))?;
    const OTHER_TEST: &str = "#[test]\nfn other() {}\n";
    let other_test = Repo::create_with_base_files(
        CONST_OLD,
        CONST_NEW,
        CONST_TEST,
        true,
        &[("tests/other.rs", OTHER_TEST)],
    )?;
    other_test.write("tests/other.rs", &format!("{OTHER_TEST}// still editing\n"))?;
    let oversized = Repo::create_with_base_files(
        CONST_OLD,
        CONST_NEW,
        CONST_TEST,
        true,
        &[("notes.txt", "small\n")],
    )?;
    oversized.write("notes.txt", &"x".repeat(300 * 1024))?;
    let unstaged = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let staged = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    staged.git(&["add", "src/lib.rs"])?;
    // Only the selected inline target differs from HEAD, and only in the
    // index: the preflight's production list is empty.
    let inline = Repo::create_uncommitted(INLINE_OLD, INLINE_NEW, "#[test]\nfn unrelated() {}\n")?;
    inline.git(&["rm", "-q", "tests/t.rs"])?;
    inline.git(&["commit", "-q", "--no-gpg-sign", "-m", "inline tests only"])?;
    inline.git(&["add", "src/lib.rs"])?;

    for (case, repo, blocked_files) in [
        ("clean", &clean, None),
        ("selected test file", &tests_only, Some(vec!["tests/t.rs"])),
        ("other test file", &other_test, Some(vec!["tests/other.rs"])),
        ("oversized file", &oversized, Some(vec!["notes.txt"])),
        ("unstaged", &unstaged, Some(vec!["src/lib.rs"])),
        ("staged", &staged, Some(vec!["src/lib.rs"])),
        ("staged inline target", &inline, Some(vec!["src/lib.rs"])),
    ] {
        let human = human_pilot(repo)?;
        let json = pilot_json(repo)?;
        assert_eq!(
            human.json["next"], json["next"],
            "{case}: the human run and the JSON run save the same next block"
        );
        let next = &json["next"];
        let premise = &next["repair_start_premise"];
        let start = printed_start(&human.terminal)
            .ok_or_else(|| format!("{case}: the terminal prints the start:\n{}", human.terminal))?;
        match blocked_files {
            None => {
                // No known block is not a clean claim: the preflight defers
                // dirty test-surface files to the start's exact check.
                assert_eq!(premise["state"], "no_known_block", "{case}: {json}");
                assert_eq!(
                    next["repair_command"].as_str(),
                    Some(start.as_str()),
                    "{case}: an unblocked premise keeps the runnable start: {json}"
                );
                assert!(
                    premise["withheld_repair_command"].is_null()
                        && premise["commit_prerequisite_command"].is_null()
                        && premise["inspect_command"].is_null()
                        && premise["files"] == serde_json::json!([]),
                    "{case}: an unblocked premise names no prerequisite: {json}"
                );
                // #16519: every start printed with no known block really
                // begins.
                let args: Vec<&str> = start.split_whitespace().skip(1).collect();
                let (code, started) = repo.ripr_status(&args)?;
                assert_eq!(code, Some(0), "{case}: the start begins:\n{started}");
                assert!(
                    !human.terminal.contains("--literal-pathspecs commit")
                        && !human.terminal.contains("commit or stash them"),
                    "{case}: the terminal agrees nothing precedes the start:\n{}",
                    human.terminal
                );
            }
            Some(files) => {
                assert_eq!(premise["state"], "commit_required", "{case}: {json}");
                assert!(
                    next["repair_command"].is_null(),
                    "{case}: a start known to refuse is not runnable JSON: {json}"
                );
                assert_eq!(
                    premise["withheld_repair_command"].as_str(),
                    Some(start.as_str()),
                    "{case}: the withheld start is the one the terminal prints: {json}"
                );
                assert_eq!(premise["files"], serde_json::json!(files), "{case}: {json}");
                let commit = premise["commit_prerequisite_command"]
                    .as_str()
                    .ok_or_else(|| format!("{case}: the commit is named: {json}"))?;
                let (commit_root, commit_files) = printed_commit(commit)?;
                assert_eq!(commit_root, repo.canonical_root()?, "{case}: {commit}");
                assert_eq!(commit_files, files, "{case}: {commit}");
                // A held inline target alone is committed by the same step
                // on every surface, not by generic "commit or stash" advice.
                for (surface, text) in
                    [("terminal", &human.terminal), ("markdown", &human.markdown)]
                {
                    assert!(
                        text.contains(commit),
                        "{case}: the {surface} prints the same commit:\n{text}"
                    );
                    assert!(
                        !text.contains("commit or stash them"),
                        "{case}: the {surface} prints the commit, not generic advice:\n{text}"
                    );
                    // #16519: a test file is not called a production change.
                    let names_test = files.iter().any(|file| file.starts_with("tests/"));
                    assert_eq!(
                        text.contains("production change"),
                        !names_test,
                        "{case}: the {surface} names what the commit records:\n{text}"
                    );
                }
                // The withheld start refuses today; after the JSON's commit it begins.
                let args: Vec<&str> = start.split_whitespace().skip(1).collect();
                let (code, refused) = repo.ripr_status(&args)?;
                assert_eq!(code, Some(2), "{case}: the start refuses:\n{refused}");
                run_printed_commit(repo, &commit_root, &commit_files)?;
                let (code, started) = repo.ripr_status(&args)?;
                assert_eq!(
                    code,
                    Some(0),
                    "{case}: after the JSON's commit the start begins:\n{started}"
                );
            }
        }
    }
    Ok(())
}

/// #16519: the start's exact surface check refuses a tracked symlink that
/// differs from HEAD, which the dirty-premise preflight defers. Pilot offers
/// no start: the symlink's copies cannot be read as file content, so no path
/// commit is known to record it (`path_commit_unsafe`), and the start pilot
/// withholds really refuses.
#[cfg(unix)]
#[test]
fn a_dirty_tracked_symlink_gets_no_runnable_start() -> Result<(), String> {
    // The symlink is committed before the change, so `HEAD~1` diffs only
    // the change, as for the regular-file cases.
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_OLD, CONST_TEST)?;
    std::os::unix::fs::symlink("a.txt", repo.0.join("link")).map_err(|e| e.to_string())?;
    repo.git(&["add", "link"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "link"])?;
    repo.write("src/lib.rs", CONST_NEW)?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
    std::fs::remove_file(repo.0.join("link")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("b.txt", repo.0.join("link")).map_err(|e| e.to_string())?;
    assert_eq!(repo.git_stdout(&["status", "--short"])?, " M link\n");

    let json = pilot_json(&repo)?;
    let next = &json["next"];
    let premise = &next["repair_start_premise"];
    assert_eq!(premise["state"], "path_commit_unsafe", "{json}");
    assert_eq!(premise["files"], serde_json::json!(["link"]), "{json}");
    assert!(
        next["repair_command"].is_null() && premise["commit_prerequisite_command"].is_null(),
        "no runnable start and no commit: {json}"
    );
    let start = premise["withheld_repair_command"]
        .as_str()
        .ok_or_else(|| format!("the withheld start is named: {json}"))?;
    let args: Vec<&str> = start.split_whitespace().skip(1).collect();
    let (code, refused) = repo.ripr_status(&args)?;
    assert_eq!(code, Some(2), "the withheld start refuses:\n{refused}");

    // Check agrees (#16646 made the finding keep its gap with a tracked
    // symlink in the tree): it names the same refusal and prints no start.
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("probe:src_lib.rs:return_value:")
            && check.contains(
                "no repair start offered: no commit ripr can print records your files as they are: `link`"
            )
            && !check.contains("ripr agent repair"),
        "check withholds the start over the dirty symlink, with its gap:\n{check}"
    );
    Ok(())
}

/// #16646: a tracked symlink outside the diff that cannot carry Rust source
/// (`link -> a.txt`, dangling) no longer refuses the changed constant's
/// reader scan, so check keeps the same returned-value finding and start it
/// gives without the link. A tracked link to a directory can carry modules
/// the scan does not read, so it still refuses and the finding has no gap
/// (the fail-closed control).
#[cfg(unix)]
#[test]
fn a_tracked_symlink_outside_the_diff_keeps_the_changed_constant_finding() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_OLD, CONST_TEST)?;
    std::os::unix::fs::symlink("a.txt", repo.0.join("link")).map_err(|e| e.to_string())?;
    repo.git(&["add", "link"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "link"])?;
    repo.write("src/lib.rs", CONST_NEW)?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "change"])?;
    let check = repo.ripr(&["check", "--base", "HEAD~1"])?;
    assert!(
        check.contains("probe:src_lib.rs:return_value:")
            && check.contains("Changed behavior: format!(\"{GREETING}, {name}\")")
            && check
                .lines()
                .any(|line| line.trim_start().starts_with("ripr repair ")),
        "a file symlink outside the diff keeps greet's finding and start:\n{check}"
    );

    std::os::unix::fs::symlink("src", repo.0.join("srclink")).map_err(|e| e.to_string())?;
    repo.git(&["add", "srclink"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "dir link"])?;
    let check = repo.ripr(&["check", "--base", "HEAD~2"])?;
    assert!(
        check.contains("probe:src_lib.rs:static_unknown:")
            && check.contains("no repair start offered: this finding has no gap ID"),
        "a directory symlink still refuses the reader scan:\n{check}"
    );
    Ok(())
}

#[test]
fn a_declared_example_must_be_covered_for_a_sole_reader_repair() -> Result<(), String> {
    for (path, source, qualifies) in [
        (
            "demo.txt",
            "fn main() { println!(\"{}\", ar::GREETING); }",
            false,
        ),
        ("demo.rs", "fn main() {}", true),
    ] {
        let manifest = format!("{CARGO_TOML}\n[[example]]\nname='demo'\npath='{path}'\n");
        let repo = Repo::create_with_base_files(
            CONST_OLD,
            CONST_NEW,
            CONST_TEST,
            true,
            &[("Cargo.toml", &manifest), (path, source)],
        )?;
        let cache = tempfile::tempdir().map_err(|error| error.to_string())?;
        let (status, check) = repo.ripr_status_env(
            &["check", "--base", "HEAD~1", "--legend"],
            &[("RIPR_CACHE_DIR", &cache.path().to_string_lossy())],
        )?;
        assert_eq!(status, Some(0), "{check}");
        assert_eq!(
            check.contains("probe:src_lib.rs:return_value:"),
            qualifies,
            "{check}"
        );
        assert_eq!(
            check
                .lines()
                .any(|line| line.trim_start().starts_with("ripr repair ")),
            qualifies,
            "{check}"
        );
        if !qualifies {
            assert!(
                check.contains("no repair start offered: this finding has no gap ID"),
                "{check}"
            );
        }
        assert!(
            repo.git_stdout(&["status", "--porcelain", "--ignored"])?
                .is_empty()
        );
    }
    Ok(())
}

/// #16409: a premise that could not be validated (here a dirty file name
/// with a line break) is `premise_unknown` in the JSON, never `clean`, with
/// `ripr check`'s advisory, and no runnable start, as on the terminal.
#[cfg(unix)]
#[test]
fn pilot_json_never_calls_an_unreadable_premise_clean() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let name = "src/x\n```\necho forged\n.rs";
    repo.write(name, "pub fn extra() -> u8 {\n    1\n}\n")?;
    repo.git(&["add", "--", name])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "extra"])?;
    repo.write(name, "pub fn extra() -> u8 {\n    2\n}\n")?;
    let human = human_pilot(&repo)?;
    let json = pilot_json(&repo)?;
    assert_eq!(human.json["next"], json["next"]);
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "premise_unknown", "{json}");
    assert!(json["next"]["repair_command"].is_null(), "{json}");
    assert!(
        premise["advisory"].as_str().is_some_and(|advisory| advisory
            .contains("could not validate the prerequisites for the repair start")
            && human.terminal.contains(advisory)),
        "the JSON carries the advisory the terminal prints: {json}\n{}",
        human.terminal
    );
    assert!(
        premise["commit_prerequisite_command"].is_null()
            && premise["withheld_repair_command"]
                .as_str()
                .is_some_and(|start| start.contains("--phase before")),
        "{json}"
    );
    Ok(())
}

/// #16409 review: `git commit -- <paths>` records each worktree copy. When a
/// file the commit would name (the selected inline target, or another dirty
/// production file) has a staged copy that differs from its worktree copy and
/// from HEAD, a path commit would replace the staged work with the worktree
/// copy, or (index-only, worktree at HEAD) commit nothing. Pilot then prints
/// no commit and no runnable start on any surface, names a read-only staged
/// diff instead, and leaves the staged blob untouched.
#[test]
fn pilot_never_prints_a_commit_over_a_staged_inline_target() -> Result<(), String> {
    const INLINE_OLD: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty > limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    const INLINE_NEW: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty >= limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    // The staged copy: the change plus a staged-only test edit.
    const INLINE_STAGED: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty >= limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n        assert_eq!(discount(1, 10), 0);\n    }\n}\n";
    const EXTRA: &str = "pub fn extra() -> u8 {\n    1\n}\n";
    // HEAD has `INLINE_OLD` (or `INLINE_NEW` when `committed`), the index
    // `INLINE_STAGED`, the worktree `INLINE_NEW`; `other` also dirties
    // `src/extra.rs` in the worktree.
    let build = |committed: bool, other: bool| -> Result<Repo, String> {
        let repo = Repo::create_with_base_files(
            INLINE_OLD,
            INLINE_NEW,
            "#[test]\nfn unrelated() {}\n",
            committed,
            &[("src/extra.rs", EXTRA)],
        )?;
        repo.git(&["rm", "-q", "tests/t.rs"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "inline tests only"])?;
        repo.write("src/lib.rs", INLINE_STAGED)?;
        repo.git(&["add", "src/lib.rs"])?;
        repo.write("src/lib.rs", INLINE_NEW)?;
        if other {
            repo.write("src/extra.rs", "pub fn extra() -> u8 {\n    2\n}\n")?;
        }
        Ok(repo)
    };
    // (case, HEAD carries the change, another file dirty, the target is
    // staged apart; the unsafe path the output must name).
    for (case, committed, other, target_staged, unsafe_path) in [
        (
            "staged apart, target alone",
            false,
            false,
            true,
            "src/lib.rs",
        ),
        (
            "staged apart, another dirty file",
            false,
            true,
            true,
            "src/lib.rs",
        ),
        ("index only, target alone", true, false, true, "src/lib.rs"),
        (
            "index only, another dirty file",
            true,
            true,
            true,
            "src/lib.rs",
        ),
        // The review's `o1`: the target only unstaged (safe), and another
        // production file staged apart (`MM`).
        (
            "unstaged target, another file staged apart",
            false,
            false,
            false,
            "src/extra.rs",
        ),
    ] {
        let repo = build(committed, other)?;
        if !target_staged {
            repo.git(&["reset", "-q", "--", "src/lib.rs"])?;
            repo.write("src/extra.rs", "pub fn extra() -> u8 {\n    3\n}\n")?;
            repo.git(&["add", "src/extra.rs"])?;
            repo.write("src/extra.rs", "pub fn extra() -> u8 {\n    2\n}\n")?;
        }
        let blob_ref = format!(":{unsafe_path}");
        let staged_blob = repo.git_stdout(&["rev-parse", &blob_ref])?;
        let status = repo.git_stdout(&["status", "--porcelain", "--", unsafe_path])?;
        assert!(
            status.starts_with("MM "),
            "{case}: precondition, {unsafe_path} is staged apart: {status:?}"
        );
        let human = human_pilot(&repo)?;
        let json = pilot_json(&repo)?;
        assert_eq!(
            human.json["next"], json["next"],
            "{case}: the human run and the JSON run save the same next block"
        );
        let next = &json["next"];
        let premise = &next["repair_start_premise"];
        assert_eq!(premise["state"], "path_commit_unsafe", "{case}: {json}");
        assert!(
            next["repair_command"].is_null()
                && premise["commit_prerequisite_command"].is_null()
                && premise["files"] == serde_json::json!([unsafe_path]),
            "{case}: no runnable start and no commit: {json}"
        );
        let inspect = premise["inspect_command"]
            .as_str()
            .ok_or_else(|| format!("{case}: a read-only inspect command: {json}"))?;
        assert_eq!(
            inspect,
            format!(
                "git -C {} --literal-pathspecs diff --cached -- {unsafe_path}",
                repo.canonical_root()?
            ),
            "{case}: {json}"
        );
        let advisory = premise["advisory"]
            .as_str()
            .ok_or_else(|| format!("{case}: an advisory: {json}"))?;
        assert!(
            advisory.contains(&format!(
                "`{unsafe_path}` has staged changes that differ from its working copy"
            )),
            "{case}: {advisory}"
        );
        for (surface, text) in [("terminal", &human.terminal), ("markdown", &human.markdown)] {
            assert!(
                !text.contains("--literal-pathspecs commit"),
                "{case}: the {surface} prints no commit:\n{text}"
            );
            assert!(
                text.contains(inspect),
                "{case}: the {surface} names the staged diff:\n{text}"
            );
        }
        assert!(
            human.terminal.contains(advisory)
                && !human.terminal.contains("1. ripr agent repair")
                && !human
                    .terminal
                    .contains("repair this gap: ripr agent repair"),
            "{case}: the terminal withholds the start with the same advisory:\n{}",
            human.terminal
        );
        assert!(
            !human.markdown.contains("ripr agent repair --root"),
            "{case}: the Markdown withholds the start:\n{}",
            human.markdown
        );
        assert_eq!(
            repo.git_stdout(&["rev-parse", &blob_ref])?,
            staged_blob,
            "{case}: producing the output leaves the staged blob untouched"
        );
    }
    Ok(())
}

/// #16409 (Devin on #16503, checked with git 2.43): a path commit records the
/// mode Git derives for the worktree, so a staged `git add --chmod=+x` over the
/// worktree's bytes would be lost, and pilot must not print that commit. An
/// intent-to-add file (`git add -N`) stages nothing, so the commit naming it
/// records it correctly and stays offered; a file staged empty and then
/// edited (`AM`) stays unsafe.
#[test]
fn pilot_reads_staged_modes_and_intent_to_add_before_printing_a_commit() -> Result<(), String> {
    const INLINE_OLD: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty > limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    const INLINE_NEW: &str = "pub fn discount(qty: u32, limit: u32) -> u32 {\n    if qty >= limit { 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(discount(12, 10) > 0);\n    }\n}\n";
    const EXTRA: &str = "pub fn extra() -> u8 {\n    1\n}\n";
    const HELPER: &str = "pub fn helper() -> u8 {\n    7\n}\n";
    // HEAD has `INLINE_OLD` and `src/extra.rs`; the worktree carries the
    // unstaged change to the inline target (a commit can record it).
    let build = || -> Result<Repo, String> {
        let repo = Repo::create_with_base_files(
            INLINE_OLD,
            INLINE_NEW,
            "#[test]\nfn unrelated() {}\n",
            false,
            &[("src/extra.rs", EXTRA)],
        )?;
        repo.git(&["rm", "-q", "tests/t.rs"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "inline tests only"])?;
        Ok(repo)
    };

    // A staged +x over edited bytes the worktree file carries without it.
    let chmod = build()?;
    chmod.write("src/extra.rs", "pub fn extra() -> u8 {\n    2\n}\n")?;
    chmod.git(&["add", "--chmod=+x", "src/extra.rs"])?;
    let stage = chmod.git_stdout(&["ls-files", "--stage", "--", "src/extra.rs"])?;
    assert!(
        stage.starts_with("100755 ")
            && stage.contains(
                chmod
                    .git_stdout(&["hash-object", "--", "src/extra.rs"])?
                    .trim()
            ),
        "precondition: only the mode is staged apart: {stage:?}"
    );
    let human = human_pilot(&chmod)?;
    let json = pilot_json(&chmod)?;
    assert_eq!(human.json["next"], json["next"], "chmod: one next block");
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "path_commit_unsafe", "chmod: {json}");
    assert!(
        json["next"]["repair_command"].is_null()
            && premise["commit_prerequisite_command"].is_null()
            && premise["files"] == serde_json::json!(["src/extra.rs"]),
        "chmod: no commit and no start: {json}"
    );
    assert_eq!(
        premise["inspect_command"],
        format!(
            "git -C {} --literal-pathspecs diff --cached -- src/extra.rs",
            chmod.canonical_root()?
        ),
        "chmod: {json}"
    );
    for (surface, text) in [("terminal", &human.terminal), ("markdown", &human.markdown)] {
        assert!(
            !text.contains("--literal-pathspecs commit")
                && !text.contains("ripr agent repair --root"),
            "chmod: the {surface} prints no commit and no start:\n{text}"
        );
    }
    assert_eq!(
        chmod.git_stdout(&["ls-files", "--stage", "--", "src/extra.rs"])?,
        stage,
        "chmod: producing the output leaves the staged entry untouched"
    );

    // Intent-to-add: nothing is staged, so the commit stays offered.
    let ita = build()?;
    ita.write("src/helper.rs", HELPER)?;
    ita.git(&["add", "-N", "src/helper.rs"])?;
    let status = ita.git_stdout(&["status", "--porcelain=v2", "--", "src/helper.rs"])?;
    assert!(
        status.starts_with("1 .A "),
        "precondition: intent-to-add: {status:?}"
    );
    let human = human_pilot(&ita)?;
    let json = pilot_json(&ita)?;
    assert_eq!(human.json["next"], json["next"], "ita: one next block");
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "commit_required", "ita: {json}");
    let files = premise["files"]
        .as_array()
        .ok_or_else(|| format!("ita: files: {json}"))?;
    assert!(
        files.iter().any(|file| file == "src/helper.rs"),
        "ita: the preflight names the intent-to-add file: {json}"
    );
    let commit = premise["commit_prerequisite_command"]
        .as_str()
        .ok_or_else(|| format!("ita: the shared commit is offered: {json}"))?;
    assert!(commit.contains(" src/helper.rs"), "ita: {commit}");
    assert!(
        human.terminal.contains(commit) && human.markdown.contains(commit),
        "ita: the human surfaces print the same commit:\n{}\n{}",
        human.terminal,
        human.markdown
    );

    // Control: a file staged empty and then edited (`AM`) loses the staged
    // copy to a path commit.
    let empty = build()?;
    empty.write("src/helper.rs", "")?;
    empty.git(&["add", "src/helper.rs"])?;
    empty.write("src/helper.rs", HELPER)?;
    let status = empty.git_stdout(&["status", "--porcelain", "--", "src/helper.rs"])?;
    assert!(
        status.starts_with("AM "),
        "precondition: staged empty, then edited: {status:?}"
    );
    let json = pilot_json(&empty)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(
        premise["state"], "path_commit_unsafe",
        "staged empty: {json}"
    );
    assert_eq!(
        premise["files"],
        serde_json::json!(["src/helper.rs"]),
        "staged empty: {json}"
    );

    // A skip-worktree target with a worktree edit: status hides it and
    // `git commit -- <target>` commits nothing ("nothing to commit"), so no
    // commit is printed for it.
    let hidden = build()?;
    hidden.git(&["update-index", "--skip-worktree", "src/lib.rs"])?;
    let status = hidden.git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
    assert!(
        status.is_empty(),
        "precondition: status hides the edit: {status:?}"
    );
    let json = pilot_json(&hidden)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(
        premise["state"], "path_commit_unsafe",
        "skip-worktree: {json}"
    );
    assert!(
        premise["commit_prerequisite_command"].is_null()
            && premise["files"] == serde_json::json!(["src/lib.rs"]),
        "skip-worktree: no commit that commits nothing: {json}"
    );

    // A staged target edit whose worktree copy matches the index, then
    // marked skip-worktree: status still reports the staged change, yet
    // `git commit -- <target>` skips the entry and records nothing.
    let staged_hidden = build()?;
    staged_hidden.git(&["add", "src/lib.rs"])?;
    staged_hidden.git(&["update-index", "--skip-worktree", "src/lib.rs"])?;
    let status = staged_hidden.git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
    assert!(
        status.starts_with("M "),
        "precondition: status reports the staged edit: {status:?}"
    );
    let json = pilot_json(&staged_hidden)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(
        premise["state"], "path_commit_unsafe",
        "staged skip-worktree: {json}"
    );
    assert!(
        premise["commit_prerequisite_command"].is_null()
            && premise["files"] == serde_json::json!(["src/lib.rs"]),
        "staged skip-worktree: no commit that commits nothing: {json}"
    );
    Ok(())
}

/// #16409 (review 6100276783): `ripr agent status` repeats pilot's recorded
/// start, never one pilot withheld over its dirty premise. A staged-apart
/// production file (`path_commit_unsafe`) leaves status with no next command
/// and pilot's own reason; once the change is committed (`no_known_block`)
/// status offers the start pilot recorded.
#[test]
fn agent_status_never_offers_a_start_pilot_withheld() -> Result<(), String> {
    let repo = Repo::create(CONST_OLD, CONST_NEW, CONST_TEST)?;
    repo.write("src/lib.rs", &format!("{CONST_NEW}// staged\n"))?;
    repo.git(&["add", "src/lib.rs"])?;
    repo.write("src/lib.rs", &format!("{CONST_NEW}// worktree\n"))?;
    let status_json = || -> Result<serde_json::Value, String> {
        let text = repo.ripr(&["agent", "status", "--root", ".", "--json"])?;
        serde_json::from_str(&text).map_err(|e| format!("status json: {e}\n{text}"))
    };

    let json = pilot_json(&repo)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "path_commit_unsafe", "{json}");
    let withheld = premise["withheld_repair_command"]
        .as_str()
        .ok_or_else(|| format!("pilot records the withheld start: {json}"))?
        .to_string();
    let advisory = premise["advisory"]
        .as_str()
        .ok_or_else(|| format!("an advisory: {json}"))?
        .to_string();
    let status = status_json()?;
    assert!(status["next_command"].is_null(), "{status}");
    let warnings = status["warnings"]
        .as_array()
        .ok_or_else(|| format!("warnings: {status}"))?;
    let warning = warnings
        .iter()
        .find(|warning| warning["kind"] == "pilot_repair_start_premise_withheld")
        .ok_or_else(|| format!("a withheld-premise warning: {status}"))?;
    let message = warning["message"].as_str().unwrap_or_default();
    assert!(message.contains(&advisory), "{message}");
    assert!(
        !status.to_string().contains(&withheld),
        "status never offers the withheld start: {status}"
    );
    assert!(
        !warnings
            .iter()
            .any(|warning| warning["kind"] == "pilot_found_no_repair_target"),
        "{status}"
    );

    // Negative: committed, the premise names nothing and status repeats
    // the start pilot recorded.
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "commit the change"])?;
    let json = pilot_json(&repo)?;
    assert_eq!(
        json["next"]["repair_start_premise"]["state"], "no_known_block",
        "{json}"
    );
    let start = json["next"]["repair_command"]
        .as_str()
        .ok_or_else(|| format!("a recorded start: {json}"))?;
    let status = status_json()?;
    assert_eq!(
        status["next_command"]["step"], "repair_attempt_before",
        "{status}"
    );
    assert_eq!(status["next_command"]["command"], start, "{status}");
    Ok(())
}

/// #16409 (round 5): status re-checks pilot's recorded commit before it
/// echoes it. A user who stages one copy and edits another after pilot
/// printed `commit_required` (`MM`) would lose the staged copy to that
/// commit, so status names a pilot rerun instead; the fresh control still
/// gets the commit.
#[test]
fn agent_status_rechecks_a_recorded_commit_before_echoing_it() -> Result<(), String> {
    let repo = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
    let json = pilot_json(&repo)?;
    let premise = &json["next"]["repair_start_premise"];
    assert_eq!(premise["state"], "commit_required", "{json}");
    let commit = premise["commit_prerequisite_command"]
        .as_str()
        .ok_or_else(|| format!("pilot records the commit: {json}"))?
        .to_string();
    let withheld_message = || -> Result<String, String> {
        let text = repo.ripr(&["agent", "status", "--root", ".", "--json"])?;
        let status: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("status json: {e}\n{text}"))?;
        assert!(status["next_command"].is_null(), "{status}");
        status["warnings"]
            .as_array()
            .and_then(|warnings| {
                warnings
                    .iter()
                    .find(|warning| warning["kind"] == "pilot_repair_start_premise_withheld")
            })
            .and_then(|warning| warning["message"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("a withheld-premise warning: {status}"))
    };

    // Fresh: the files are as pilot saw them, so status echoes the commit.
    let fresh = withheld_message()?;
    assert!(fresh.contains(&commit), "fresh: {fresh}");

    // The echo is rebuilt from the checked files under the current root,
    // never copied: an artifact whose commit names another root and another
    // file still yields the commit over exactly `files` here.
    let summary_path = repo.0.join("target/ripr/pilot/pilot-summary.json");
    let recorded = std::fs::read_to_string(&summary_path).map_err(|e| e.to_string())?;
    let rewrite = |edit: &dyn Fn(&mut serde_json::Value)| -> Result<(), String> {
        let mut summary: serde_json::Value =
            serde_json::from_str(&recorded).map_err(|e| e.to_string())?;
        edit(&mut summary["next"]["repair_start_premise"]);
        std::fs::write(&summary_path, summary.to_string()).map_err(|e| e.to_string())
    };
    rewrite(&|premise| {
        premise["commit_prerequisite_command"] = serde_json::json!(
            "git -C /elsewhere --literal-pathspecs commit -m \"<message>\" -- src/other.rs"
        );
    })?;
    let rebuilt = withheld_message()?;
    let expected = format!(
        "git -C {} --literal-pathspecs commit -m \"<message>\" -- src/lib.rs",
        repo.canonical_root()?
    );
    assert_eq!(commit, expected, "precondition: pilot's own commit");
    assert!(
        rebuilt.contains(&format!("run `{expected}`, then"))
            && !rebuilt.contains("/elsewhere")
            && !rebuilt.contains("src/other.rs"),
        "mismatched artifact: {rebuilt}"
    );

    // A recorded file in none of HEAD, the index or the worktree: the
    // commit would fail, so status names a pilot rerun.
    rewrite(&|premise| premise["files"] = serde_json::json!(["src/gone.rs"]))?;
    let gone = withheld_message()?;
    assert!(
        !gone.contains("--literal-pathspecs commit") && gone.contains("rerun `ripr pilot --root"),
        "missing file: {gone}"
    );
    std::fs::write(&summary_path, &recorded).map_err(|e| e.to_string())?;

    // Stale: staged "3", worktree "4", with no pilot rerun.
    repo.write("src/lib.rs", &format!("{CONST_NEW}// 3\n"))?;
    repo.git(&["add", "src/lib.rs"])?;
    repo.write("src/lib.rs", &format!("{CONST_NEW}// 4\n"))?;
    let staged = repo.git_stdout(&["rev-parse", ":src/lib.rs"])?;
    let stale = withheld_message()?;
    assert!(
        !stale.contains(&commit) && !stale.contains("--literal-pathspecs commit"),
        "stale: no commit over the staged copy: {stale}"
    );
    assert!(stale.contains("rerun `ripr pilot --root"), "stale: {stale}");
    assert_eq!(
        repo.git_stdout(&["rev-parse", ":src/lib.rs"])?,
        staged,
        "stale: status leaves the staged blob untouched"
    );

    // Controls (review thread 4729679806): no hazard is not enough. Once the
    // edit is committed, or reverted, HEAD, the index and the worktree agree,
    // so the recorded commit would record nothing: status names a rerun.
    for (case, settle) in [
        (
            "already committed",
            &["commit", "-q", "--no-gpg-sign", "-am", "commit it"][..],
        ),
        ("reverted", &["checkout", "-q", "--", "src/lib.rs"][..]),
    ] {
        let control = Repo::create_uncommitted(CONST_OLD, CONST_NEW, CONST_TEST)?;
        let json = pilot_json(&control)?;
        assert_eq!(
            json["next"]["repair_start_premise"]["state"], "commit_required",
            "{case}: {json}"
        );
        control.git(settle)?;
        let status = control.git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
        assert!(
            status.is_empty(),
            "{case}: precondition, nothing to commit: {status:?}"
        );
        let text = control.ripr(&["agent", "status", "--root", ".", "--json"])?;
        let report: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{case}: status json: {e}\n{text}"))?;
        assert!(report["next_command"].is_null(), "{case}: {report}");
        let message = report["warnings"]
            .as_array()
            .and_then(|warnings| {
                warnings
                    .iter()
                    .find(|warning| warning["kind"] == "pilot_repair_start_premise_withheld")
            })
            .and_then(|warning| warning["message"].as_str())
            .ok_or_else(|| format!("{case}: a withheld-premise warning: {report}"))?;
        assert!(
            !message.contains("--literal-pathspecs commit")
                && message.contains("rerun `ripr pilot --root"),
            "{case}: no commit that records nothing: {message}"
        );
    }
    Ok(())
}
