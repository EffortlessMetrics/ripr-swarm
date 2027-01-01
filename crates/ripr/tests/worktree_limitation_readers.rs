//! Readers of a `review-comments` run receipt whose working tree is not the
//! head commit (#19107).
//!
//! `ripr review-comments` records `worktree_differs_from_head` and a `null`
//! `reusable_cache_identity` when the tracked files it read are not the
//! `head_sha` commit (#19023). Each reader that names the head commit must
//! carry that through: the gate's `producer_subject`, `pr-ledger record` and
//! the `pr-comments summary` footer. Every receipt here comes from a real
//! `review-comments` run, once on a tree with an uncommitted tracked edit and
//! once on the head commit as the unchanged control.

use serde_json::Value;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const CHECK_JSON: &str = "target/ripr/pr/check.json";
const COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const GATE_JSON: &str = "target/ripr/reports/gate-decision.json";
const LEDGER_FROM_GATE_JSON: &str = "target/ripr/reports/ledger-from-gate.json";
const LEDGER_FROM_GUIDANCE_JSON: &str = "target/ripr/reports/ledger-from-guidance.json";
const LEDGER_FROM_GUIDANCE_MD: &str = "target/ripr/reports/ledger-from-guidance.md";
const SUMMARY_REQUEST_JSON: &str = "target/ripr/review/summary/summary-request.json";
const DIFFERS: &str = "worktree_differs_from_head";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_fixture_source(root: &Path, relative: &str) -> Result<(), String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/boundary_gap/input")
        .join(relative);
    let destination = root.join(relative);
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::copy(&source, &destination)
        .map_err(|error| format!("copy {}: {error}", source.display()))?;
    Ok(())
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            message,
        ],
    )
    .map_err(|error| format!("fixture commit: {error}"))
}

/// A two-commit repository whose head changes the boundary predicate. `.gitignore`
/// keeps the reports this test writes under `target/` out of the tracked set.
fn build_changed_repo(label: &str) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-worktree-readers-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let root = &fixture.0;
    for relative in ["Cargo.toml", "src/lib.rs", "tests/pricing.rs"] {
        copy_fixture_source(root, relative)?;
    }
    std::fs::write(root.join(".gitignore"), "target/\n")
        .map_err(|error| format!("write .gitignore: {error}"))?;
    fixture_git_ok(root, &["init"]).map_err(|error| format!("git init: {error}"))?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])
        .map_err(|error| format!("git config: {error}"))?;
    fixture_git_ok(
        root,
        &[
            "add",
            ".gitignore",
            "Cargo.toml",
            "src/lib.rs",
            "tests/pricing.rs",
        ],
    )
    .map_err(|error| format!("git add: {error}"))?;
    commit(root, "fixture")?;

    let source = root.join("src/lib.rs");
    let old = std::fs::read_to_string(&source)
        .map_err(|error| format!("read {}: {error}", source.display()))?;
    let changed = old.replace(
        "amount >= discount_threshold",
        "amount > discount_threshold",
    );
    if changed == old {
        return Err("fixture change did not alter its predicate".to_string());
    }
    std::fs::write(&source, changed)
        .map_err(|error| format!("write {}: {error}", source.display()))?;
    fixture_git_ok(root, &["add", "src/lib.rs"]).map_err(|error| format!("git add: {error}"))?;
    commit(root, "change the boundary predicate")?;
    Ok(fixture)
}

/// An uncommitted edit to a tracked file: the tree is no longer the head commit.
fn dirty_a_tracked_file(root: &Path) -> Result<(), String> {
    let path = root.join("tests/pricing.rs");
    let mut text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    text.push_str("\n// uncommitted edit\n");
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn ripr(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .current_dir(root)
        .args(args)
        .env_remove("RIPR_GATE_MODE");
    command
}

fn run(root: &Path, args: &[&str]) -> Result<Output, String> {
    ripr(root, args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn run_ok(root: &Path, args: &[&str]) -> Result<Output, String> {
    let output = run(root, args)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(diagnose(args, &output))
    }
}

fn diagnose(args: &[&str], output: &Output) -> String {
    format!(
        "ripr {args:?} exited {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn strings(value: &Value, pointer: &str) -> Vec<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// What each reader produced for one `review-comments` run.
struct Readers {
    head_sha: String,
    comments: Value,
    gate: Value,
    ledger_from_gate: Value,
    ledger_from_guidance: Value,
    ledger_markdown: String,
    summary_advisory: String,
    summary_blocking: String,
}

fn summary_body(root: &Path, head_sha: &str, gate_mode: Option<&str>) -> Result<String, String> {
    let args = [
        "pr-comments",
        "summary",
        "--root",
        ".",
        "--pull-request",
        "7",
        "--head-sha",
        head_sha,
        "--pr-guidance",
        COMMENTS_JSON,
    ];
    let mut command = ripr(root, &args);
    if let Some(mode) = gate_mode {
        command.env("RIPR_GATE_MODE", mode);
    }
    let output = command
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(diagnose(&args, &output));
    }
    read_json(&root.join(SUMMARY_REQUEST_JSON))?
        .get("body")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "summary-request.json has no body".to_string())
}

fn run_readers(label: &str, dirty: bool) -> Result<Readers, String> {
    let fixture = build_changed_repo(label)?;
    let root = &fixture.0;
    for relative in [
        "target/ripr/pr",
        "target/ripr/review",
        "target/ripr/reports",
    ] {
        std::fs::create_dir_all(root.join(relative))
            .map_err(|error| format!("create {relative}: {error}"))?;
    }

    let check_args = [
        "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
    ];
    let check_file = File::create(root.join(CHECK_JSON))
        .map_err(|error| format!("create {CHECK_JSON}: {error}"))?;
    let check = ripr(root, &check_args)
        .stdout(Stdio::from(check_file))
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !check.status.success() {
        return Err(diagnose(&check_args, &check));
    }
    // After `check`, so its output still describes the committed range that
    // `review-comments --check-output` requires; the edit lands before the
    // run whose receipt is under test.
    if dirty {
        dirty_a_tracked_file(root)?;
    }

    run_ok(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--check-output",
            CHECK_JSON,
            "--out",
            COMMENTS_JSON,
        ],
    )?;
    let comments = read_json(&root.join(COMMENTS_JSON))?;
    let receipt_sha = |field: &str| {
        comments
            .pointer(&format!("/run_receipt/{field}"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("run_receipt has no {field}: {comments}"))
    };
    let base_sha = receipt_sha("base_sha")?;
    let head_sha = receipt_sha("head_sha")?;
    if head_sha.len() != 40 {
        return Err(format!("head_sha did not resolve to a commit: {head_sha}"));
    }

    // Exit 3 (blocked) is an ordinary result here; the decision file is the subject.
    let gate_args = [
        "gate",
        "evaluate",
        "--root",
        ".",
        "--pr-guidance",
        COMMENTS_JSON,
        "--mode",
        "acknowledgeable",
        "--out",
        GATE_JSON,
    ];
    let gate_output = run(root, &gate_args)?;
    let gate = read_json(&root.join(GATE_JSON))
        .map_err(|error| format!("{error}\n{}", diagnose(&gate_args, &gate_output)))?;

    run_ok(
        root,
        &[
            "pr-ledger",
            "record",
            "--root",
            ".",
            "--pr-number",
            "7",
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--gate",
            GATE_JSON,
            "--out",
            LEDGER_FROM_GATE_JSON,
        ],
    )?;
    run_ok(
        root,
        &[
            "pr-ledger",
            "record",
            "--root",
            ".",
            "--pr-number",
            "7",
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--pr-guidance",
            COMMENTS_JSON,
            "--out",
            LEDGER_FROM_GUIDANCE_JSON,
            "--out-md",
            LEDGER_FROM_GUIDANCE_MD,
        ],
    )?;
    let ledger_markdown = std::fs::read_to_string(root.join(LEDGER_FROM_GUIDANCE_MD))
        .map_err(|error| format!("read {LEDGER_FROM_GUIDANCE_MD}: {error}"))?;

    Ok(Readers {
        summary_advisory: summary_body(root, &head_sha, None)?,
        summary_blocking: summary_body(root, &head_sha, Some("acknowledgeable"))?,
        ledger_from_gate: read_json(&root.join(LEDGER_FROM_GATE_JSON))?,
        ledger_from_guidance: read_json(&root.join(LEDGER_FROM_GUIDANCE_JSON))?,
        ledger_markdown,
        head_sha,
        comments,
        gate,
    })
}

fn receipt_categories(comments: &Value) -> Vec<String> {
    comments
        .pointer("/run_receipt/limitations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|limitation| limitation.get("category").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

fn require(condition: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message()) }
}

#[test]
fn every_reader_says_a_dirty_tree_is_not_the_head_commit() -> Result<(), String> {
    let readers = run_readers("dirty", true)?;
    let short: String = readers.head_sha.chars().take(7).collect();

    // The stimulus: a real receipt that records the difference.
    require(
        receipt_categories(&readers.comments).contains(&DIFFERS.to_string()),
        || format!("receipt has no {DIFFERS} limitation: {}", readers.comments),
    )?;
    require(
        readers
            .comments
            .pointer("/run_receipt/reusable_cache_identity")
            .is_some_and(Value::is_null),
        || "receipt on a dirty tree kept a reusable identity".to_string(),
    )?;

    // Gate: the producer subject carries the limitation and a warning says so.
    let producer = readers
        .gate
        .pointer("/subject/inputs/pr_guidance/producer_subject")
        .ok_or_else(|| format!("gate has no producer_subject: {}", readers.gate))?;
    require(
        producer.get("worktree_limitation").and_then(Value::as_str) == Some(DIFFERS),
        || format!("producer_subject does not carry {DIFFERS}: {producer}"),
    )?;
    require(
        producer.get("head_sha").and_then(Value::as_str) == Some(readers.head_sha.as_str()),
        || format!("producer_subject lost the diff range head: {producer}"),
    )?;
    let names_it = |warning: &String| {
        warning.starts_with(DIFFERS)
            && warning.contains(&readers.head_sha)
            && warning.contains("does not describe that commit")
    };
    let gate_warnings = strings(&readers.gate, "/warnings");
    require(gate_warnings.iter().any(names_it), || {
        format!("gate warnings do not disclose {DIFFERS}: {gate_warnings:?}")
    })?;

    // pr-ledger record: the same disclosure from the gate decision alone and
    // from the guidance document alone, in JSON and in Markdown.
    for (source, ledger) in [
        ("--gate", &readers.ledger_from_gate),
        ("--pr-guidance", &readers.ledger_from_guidance),
    ] {
        let warnings = strings(ledger, "/warnings");
        require(warnings.iter().filter(|w| names_it(w)).count() == 1, || {
            format!("ledger from {source} does not disclose {DIFFERS} once: {warnings:?}")
        })?;
    }
    require(
        readers.ledger_markdown.contains(DIFFERS)
            && readers
                .ledger_markdown
                .contains("does not describe that commit"),
        || {
            format!(
                "ledger Markdown does not disclose {DIFFERS}:\n{}",
                readers.ledger_markdown
            )
        },
    )?;

    // Summary comment: neither footer calls the report evidence for the head.
    let claim = format!("tatic evidence for `{short}`");
    let disclosure = format!(
        "tatic evidence read from a working tree that differs from `{short}`, so it does not describe that commit."
    );
    for (mode, body) in [
        ("advisory", &readers.summary_advisory),
        ("blocking", &readers.summary_blocking),
    ] {
        require(body.contains(&disclosure) && !body.contains(&claim), || {
            format!("{mode} summary footer still names the head as its subject:\n{body}")
        })?;
    }
    require(
        readers
            .summary_blocking
            .contains("so this check can block merging")
            && readers
                .summary_advisory
                .contains("it does not block merging"),
        || "summary footers lost their blocking statement".to_string(),
    )
}

#[test]
fn readers_are_unchanged_when_the_tree_is_the_head_commit() -> Result<(), String> {
    let readers = run_readers("clean", false)?;
    let short: String = readers.head_sha.chars().take(7).collect();

    require(
        receipt_categories(&readers.comments)
            .iter()
            .all(|category| !category.starts_with("worktree_")),
        || {
            format!(
                "clean tree recorded a worktree limitation: {}",
                readers.comments
            )
        },
    )?;
    require(
        readers
            .comments
            .pointer("/run_receipt/reusable_cache_identity")
            .is_some_and(Value::is_string),
        || "clean tree has no reusable identity".to_string(),
    )?;

    let producer = readers
        .gate
        .pointer("/subject/inputs/pr_guidance/producer_subject")
        .ok_or_else(|| format!("gate has no producer_subject: {}", readers.gate))?;
    require(producer.get("worktree_limitation").is_none(), || {
        format!("bound producer_subject gained a field: {producer}")
    })?;
    for (name, document) in [
        ("gate", &readers.gate),
        ("ledger from --gate", &readers.ledger_from_gate),
        ("ledger from --pr-guidance", &readers.ledger_from_guidance),
    ] {
        let warnings = strings(document, "/warnings");
        require(
            warnings.iter().all(|warning| !warning.contains("worktree")),
            || format!("{name} warns about the working tree on a clean run: {warnings:?}"),
        )?;
    }
    require(
        readers.summary_advisory.contains(&format!(
            "<sub>Advisory static evidence for `{short}`. Not a mutation run, not coverage, and it does not block merging.</sub>"
        )),
        || format!("advisory footer changed:\n{}", readers.summary_advisory),
    )?;
    require(
        readers.summary_blocking.contains(&format!(
            "<sub>Static evidence for `{short}`. Not a mutation run and not coverage. Not advisory: `RIPR_GATE_MODE` is set to `acknowledgeable`, so this check can block merging.</sub>"
        )),
        || format!("blocking footer changed:\n{}", readers.summary_blocking),
    )
}

/// #21184: `calibrated-gate` is the mode that blocks on a change nobody
/// judged. Guidance read from files that are not the head commit's judged that
/// commit no more than an unparsed file does, so it blocks there and no label
/// lifts it. `acknowledgeable` keeps the warning, and the same baseline on the
/// head commit itself does not block.
#[test]
fn calibrated_gate_blocks_when_the_guidance_was_not_read_from_the_head_commit() -> Result<(), String>
{
    const BASELINE_JSON: &str = "target/ripr/reports/baseline.json";
    const BLOCKS: &str = "calibrated-gate blocks while the PR guidance was not shown to be read";
    let fixture = build_changed_repo("calibrated")?;
    let root = &fixture.0;
    std::fs::create_dir_all(root.join("target/ripr/reports"))
        .map_err(|error| format!("create reports: {error}"))?;
    let gate = |mode: &str, extra: &[&str]| -> Result<(Value, Output), String> {
        let mut args = vec![
            "gate", "check", "--root", ".", "--base", "HEAD~1", "--mode", mode, "--out", GATE_JSON,
        ];
        args.extend_from_slice(extra);
        let output = run(root, &args)?;
        let report = read_json(&root.join(GATE_JSON))
            .map_err(|error| format!("{error}\n{}", diagnose(&args, &output)))?;
        Ok((report, output))
    };

    gate("acknowledgeable", &[])?;
    run_ok(
        root,
        &[
            "baseline",
            "create",
            "--from",
            GATE_JSON,
            "--out",
            BASELINE_JSON,
        ],
    )?;
    let calibrated = ["--baseline", BASELINE_JSON, "--label", "ripr-waive"];
    let (clean, clean_output) = gate("calibrated-gate", &calibrated)?;
    assert_eq!(clean_output.status.code(), Some(0), "{clean}");
    assert!(!clean["warnings"].to_string().contains(BLOCKS), "{clean}");

    dirty_a_tracked_file(root)?;
    let (blocked, blocked_output) = gate("calibrated-gate", &calibrated)?;
    assert_eq!(blocked["status"], "blocked", "{blocked}");
    assert_eq!(blocked_output.status.code(), Some(3), "{blocked}");
    assert_eq!(blocked["summary"]["blocking"], 0, "{blocked}");
    let warnings = blocked["warnings"].to_string();
    assert!(
        warnings.contains(BLOCKS) && warnings.contains(DIFFERS),
        "{warnings}"
    );
    let stderr = String::from_utf8_lossy(&blocked_output.stderr);
    assert!(
        stderr.contains("the PR guidance does not describe the head commit")
            && stderr.contains("Check out that commit"),
        "{stderr}"
    );

    let (advisory, advisory_output) = gate("acknowledgeable", &["--label", "ripr-waive"])?;
    assert_eq!(advisory_output.status.code(), Some(0), "{advisory}");
    let warnings = advisory["warnings"].to_string();
    assert!(
        warnings.contains(DIFFERS) && !warnings.contains(BLOCKS),
        "{warnings}"
    );
    Ok(())
}

/// One `gate check` on the fixture: exit code, stderr, and the decision.
fn gate_check(root: &Path) -> Result<(Option<i32>, String, Value), String> {
    let output = run(
        root,
        &[
            "gate",
            "check",
            "--base",
            "HEAD~1",
            "--mode",
            "acknowledgeable",
        ],
    )?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        read_json(&root.join(GATE_JSON))?,
    ))
}

/// #20354: a Rust source file Git does not track is read as evidence like any
/// other file on disk, so a tree that holds one is not the head commit even
/// when every tracked file matches. Before, the comparison looked at tracked
/// files only and an untracked test could turn a blocked commit into `pass`
/// with no warning. A gitignored source file is read the same way. A file that
/// is not Rust source (notes, data, a Python script) changes nothing.
#[test]
fn an_untracked_source_file_is_not_the_head_commit() -> Result<(), String> {
    let fixture = build_changed_repo("untracked-source")?;
    let root = &fixture.0;
    let says_differs = |decision: &Value| {
        strings(decision, "/warnings")
            .iter()
            .any(|warning| warning.starts_with(DIFFERS))
    };

    let (control_exit, control_stderr, control) = gate_check(root)?;
    require(
        control_exit == Some(3) && !says_differs(&control) && !control_stderr.contains(DIFFERS),
        || format!("control: exit {control_exit:?}\n{control_stderr}\n{control:#}"),
    )?;

    std::fs::write(root.join("NOTES.md"), "scratch notes\n")
        .map_err(|error| format!("write NOTES.md: {error}"))?;
    std::fs::write(root.join("data.json"), "{}\n")
        .map_err(|error| format!("write data.json: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        exit == Some(3) && !says_differs(&decision) && !stderr.contains(DIFFERS),
        || format!("untracked notes and data: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;

    let extra = "#[test]\nfn extra() {\n    assert_eq!(1 + 1, 2);\n}\n";
    std::fs::write(root.join("tests/extra.rs"), extra)
        .map_err(|error| format!("write tests/extra.rs: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        says_differs(&decision)
            && decision["status"] != "pass"
            && stderr.contains("untracked files")
            && stderr.contains("`tests/extra.rs`"),
        || format!("untracked test: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;
    let comments = read_json(&root.join(COMMENTS_JSON))?;
    require(
        receipt_categories(&comments).contains(&DIFFERS.to_string())
            && comments["run_receipt"]["reusable_cache_identity"].is_null(),
        || format!("receipt: {:#}", comments["run_receipt"]),
    )?;

    // One line of stderr per warning: a line break in a file name is spelled
    // out, so its tail cannot print as a line of its own.
    #[cfg(unix)]
    {
        let forged = root.join("tests/a\nripr: forged.rs");
        std::fs::write(&forged, extra).map_err(|error| format!("write forged name: {error}"))?;
        let (_, stderr, _) = gate_check(root)?;
        require(
            stderr.contains("tests/a\\u{0a}ripr: forged.rs")
                && !stderr.lines().any(|line| line.starts_with("ripr: forged")),
            || format!("file name with a line break:\n{stderr}"),
        )?;
        std::fs::remove_file(&forged).map_err(|error| format!("remove forged name: {error}"))?;
    }
    std::fs::remove_file(root.join("tests/extra.rs"))
        .map_err(|error| format!("remove tests/extra.rs: {error}"))?;

    // A file this run does not read is not evidence. The fixture enables Rust
    // only, so an untracked Python script leaves the blocked commit blocked
    // with no warning, as does a lock link that points nowhere.
    std::fs::create_dir_all(root.join("scripts"))
        .map_err(|error| format!("create scripts: {error}"))?;
    std::fs::write(root.join("scripts/tool.py"), "print('x')\n")
        .map_err(|error| format!("write scripts/tool.py: {error}"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("nobody@nowhere.1", root.join("src/.#lib.rs"))
        .map_err(|error| format!("write lock link: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        exit == Some(3) && !says_differs(&decision) && !stderr.contains(DIFFERS),
        || format!("files the run does not read: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;
    #[cfg(unix)]
    std::fs::remove_file(root.join("src/.#lib.rs"))
        .map_err(|error| format!("remove lock link: {error}"))?;

    // Gitignored source. The walk skips a whole ignored directory, so a file
    // there is not read and not named. An ignore rule for single files does
    // not stop the walk, so such a file is read and named, also in a folder
    // with a dependency-like name.
    std::fs::write(
        root.join(".gitignore"),
        "target/\nlocal/\nscripts/\n*_local.rs\n",
    )
    .map_err(|error| format!("write .gitignore: {error}"))?;
    fixture_git_ok(root, &["add", ".gitignore"]).map_err(|error| format!("git add: {error}"))?;
    commit(root, "ignore local")?;
    std::fs::create_dir_all(root.join("local"))
        .map_err(|error| format!("create local: {error}"))?;
    std::fs::write(root.join("local/extra.rs"), extra)
        .map_err(|error| format!("write local/extra.rs: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        !says_differs(&decision) && !stderr.contains(DIFFERS),
        || format!("ignored directory: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;
    std::fs::create_dir_all(root.join("tests/vendor"))
        .map_err(|error| format!("create tests/vendor: {error}"))?;
    std::fs::write(root.join("tests/vendor/extra_local.rs"), extra)
        .map_err(|error| format!("write tests/vendor/extra_local.rs: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        says_differs(&decision)
            && decision["status"] != "pass"
            && stderr.contains("`tests/vendor/extra_local.rs`")
            && !stderr.contains("local/extra.rs`,"),
        || format!("gitignored source file: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;
    std::fs::remove_file(root.join("tests/vendor/extra_local.rs"))
        .map_err(|error| format!("remove tests/vendor/extra_local.rs: {error}"))?;

    // A workspace member that is an untracked checkout of its own. Git lists
    // it as one directory, and the walk reads its files, so they are named.
    let manifest = root.join("Cargo.toml");
    let mut text =
        std::fs::read_to_string(&manifest).map_err(|error| format!("read Cargo.toml: {error}"))?;
    text.push_str("\n[workspace]\nmembers = [\"helper\"]\n");
    std::fs::write(&manifest, text).map_err(|error| format!("write Cargo.toml: {error}"))?;
    fixture_git_ok(root, &["add", "Cargo.toml"]).map_err(|error| format!("git add: {error}"))?;
    commit(root, "declare helper member")?;
    let helper = root.join("helper");
    std::fs::create_dir_all(helper.join("tests"))
        .map_err(|error| format!("create helper: {error}"))?;
    std::fs::create_dir_all(helper.join("src"))
        .map_err(|error| format!("create helper/src: {error}"))?;
    std::fs::write(
        helper.join("Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| format!("write helper/Cargo.toml: {error}"))?;
    std::fs::write(helper.join("src/lib.rs"), "")
        .map_err(|error| format!("write helper/src/lib.rs: {error}"))?;
    std::fs::write(helper.join("tests/extra.rs"), extra)
        .map_err(|error| format!("write helper/tests/extra.rs: {error}"))?;
    fixture_git_ok(&helper, &["init"]).map_err(|error| format!("git init helper: {error}"))?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        says_differs(&decision) && stderr.contains("`helper/tests/extra.rs`"),
        || format!("untracked member checkout: exit {exit:?}\n{stderr}\n{decision:#}"),
    )?;

    // A configuration that leaves Rust out of `[languages]` does not stop
    // review guidance reading Rust evidence, so the files are still named.
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )
    .map_err(|error| format!("write ripr.toml: {error}"))?;
    fixture_git_ok(root, &["add", "ripr.toml"]).map_err(|error| format!("git add: {error}"))?;
    commit(root, "python only")?;
    let (exit, stderr, decision) = gate_check(root)?;
    require(
        says_differs(&decision) && stderr.contains("`helper/tests/extra.rs`"),
        || format!("Rust not enabled: exit {exit:?}\n{stderr}\n{decision:#}"),
    )
}
