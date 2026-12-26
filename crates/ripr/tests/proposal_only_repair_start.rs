//! #13203 A0: a seam whose only repair target is a producer-owned new-test
//! proposal (`Proposed`, InlineUnit or Integration) may start a repair, with the
//! card's workspace identity minted by the producer; every proposal the
//! producer does not admit still refuses with the no-target text.
//!
//! Real binary: `ripr agent repair --phase before` over small libraries. The
//! oracles are the command's exit and stderr and the retained edit-cage
//! baseline policy; nothing here reimplements admission or the cage.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;
#[path = "common/printed_words.rs"]
mod printed_words;

use common::fixture_git::{fixture_git_ok, fixture_git_output};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const PROPOSED_FILE: &str = "tests/discounted_total.rs";

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn combined(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "."])?;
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
}

/// A seam the producer admits no proposal for is refused before any attempt
/// exists, by the existing no-route refusal (the no-target text is for the
/// proposal-without-identity case, which no real producer output reaches).
const NOT_STARTED_TEXT: &str = "disposition=not_started";
const NO_TEST_ROUTE_CODE: &str = "code=no_test_route";
const NO_SAFE_TEST_REASON: &str = "found no test in `tests/` that it can safely add to";
const AMBIGUOUS_MODULES_REASON: &str = "has 2 test modules";

const PRICE_FN: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";

/// A library with one public seam without a test and an unrelated integration test,
/// which establishes the `tests/` layout the integration proposal requires.
fn fixture(label: &str) -> Result<Fixture, String> {
    fixture_with(label, PRICE_FN, true)
}

/// `lib_source` is the library root; `with_tests_layout` adds an unrelated
/// `tests/smoke.rs` (the layout an integration proposal needs).
fn fixture_with(label: &str, lib_source: &str, with_tests_layout: bool) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-{label}-{stamp}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
    let owned = Fixture { root: root.clone() };
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"proposal_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"proposal_fixture\"\npath = \"src/lib.rs\"\n",
    )?;
    write(&root, "src/lib.rs", lib_source)?;
    if with_tests_layout {
        write(&root, "tests/smoke.rs", "#[test]\nfn smoke() {}\n")?;
    }
    write(&root, ".gitignore", "/target/\n")?;
    fixture_git_ok(&root, &["init"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_all(&root, "fixture")?;
    Ok(owned)
}

fn stdout_json(output: &Output) -> Result<Value, String> {
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("stdout is not JSON: {error}\n{}", combined(output)))
}

fn seam_id(root: &Path, root_arg: &str) -> Result<String, String> {
    let output = run_ripr(
        root,
        &[
            "check",
            "--root",
            root_arg,
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
        ],
    )?;
    if !output.status.success() {
        return Err(format!("repo-exposure failed: {}", combined(&output)));
    }
    stdout_json(&output)?
        .pointer("/seams/0/seam_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "fixture produced no seam".to_string())
}

struct Attempt {
    id: String,
}

fn start(root: &Path) -> Result<Output, String> {
    let root_arg = root.display().to_string();
    let seam = seam_id(root, &root_arg)?;
    run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--json",
            "--root",
            &root_arg,
            "--seam-id",
            &seam,
            "--phase",
            "before",
        ],
    )
}

fn begin(root: &Path) -> Result<Attempt, String> {
    let output = start(root)?;
    if !output.status.success() {
        return Err(format!("before phase failed: {}", combined(&output)));
    }
    let id = stdout_json(&output)?
        .pointer("/repair_attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or("before phase named no attempt")?
        .to_owned();
    Ok(Attempt { id })
}

fn manifest(root: &Path, attempt: &Attempt) -> Result<Value, String> {
    let path = root
        .join("target/ripr/repair-attempts")
        .join(&attempt.id)
        .join("attempt.json");
    let bytes = fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parse manifest: {error}"))
}

fn retained(root: &Path, manifest: &Value, role: &str) -> Result<Value, String> {
    let relative = manifest
        .pointer("/artifacts")
        .and_then(Value::as_array)
        .and_then(|artifacts| {
            artifacts
                .iter()
                .find(|artifact| artifact.get("role").and_then(Value::as_str) == Some(role))
        })
        .and_then(|artifact| artifact.get("path").and_then(Value::as_str))
        .ok_or_else(|| format!("manifest has no {role} artifact"))?;
    let bytes = fs::read(root.join(relative)).map_err(|error| format!("read {role}: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parse {role}: {error}"))
}

/// The cage the started attempt enforces, read from the retained baseline.
fn cage_policy(root: &Path, attempt: &Attempt) -> Result<Value, String> {
    let before = manifest(root, attempt)?;
    let baseline = retained(root, &before, "edit_cage_baseline")?;
    baseline
        .pointer("/policy")
        .cloned()
        .ok_or_else(|| format!("baseline has no policy:\n{baseline}"))
}

/// #13383: the product's printed stub command must use the same proposed
/// integration target as the retained attempt, without editing production.
#[test]
fn printed_kind_stub_stays_inside_the_retained_repair_cage() -> Result<(), String> {
    let fixture = fixture("printed kind cage")?;
    let root = &fixture.root;
    let source = PRICE_FN.replace(
        "amount >= discount_threshold",
        "amount > discount_threshold",
    );
    write(root, "src/lib.rs", &source)?;
    let check = run_ripr(root, &["check", "--worktree"])?;
    assert!(check.status.success(), "{}", combined(&check));
    let text = combined(&check);
    let command = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("ripr agent stub "))
        .ok_or_else(|| format!("check printed no stub command:\n{text}"))?;
    let mut words = vec!["agent".to_string(), "stub".to_string()];
    words.extend(printed_words::printed_words(command)?);
    assert!(
        words
            .windows(4)
            .any(|args| args == ["--at", "src/lib.rs:2", "--kind", "predicate"])
    );
    words.push("--write".to_string());
    let args: Vec<&str> = words.iter().map(String::as_str).collect();
    commit_all(root, "changed boundary")?;
    let attempt = begin(root)?;
    let policy = cage_policy(root, &attempt)?;
    assert_eq!(
        policy
            .pointer("/selected_target/path")
            .and_then(Value::as_str),
        Some(PROPOSED_FILE)
    );
    let selected = seam_id(root, ".")?;
    let mut previews = Vec::new();
    for selector in [
        vec!["--at", "src/lib.rs:2", "--kind", "predicate"],
        vec!["--at", "src/lib.rs:2"],
        vec!["--seam-id", selected.as_str()],
    ] {
        let mut preview_args = vec!["agent", "stub", "--json"];
        preview_args.extend(selector);
        let preview = run_ripr(root, &preview_args)?;
        assert!(preview.status.success(), "{}", combined(&preview));
        previews.push(stdout_json(&preview)?);
    }
    for preview in &previews {
        assert_eq!(preview["seam_id"], selected);
        assert_eq!(preview["placement"]["file"], PROPOSED_FILE);
        assert_eq!(
            preview["next_repair"]["allowed_edit_surface"],
            PROPOSED_FILE
        );
        assert!(preview["next_repair"].get("placement_divergence").is_none());
        assert_eq!(preview["placement"], previews[0]["placement"]);
        assert_eq!(preview["next_repair"], previews[0]["next_repair"]);
    }
    let output = run_ripr(root, &args)?;
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(
        fixture_git_output(root, &["status", "--porcelain", "--untracked-files=all"])?.trim(),
        format!("?? {PROPOSED_FILE}"),
        "the stub may create only the admitted test file outside ignored build records"
    );
    // A new-test proposal attempt finishes only with a recorded focused
    // result (#13203), so the cage audit is reached through the after phase
    // with a result bound to this attempt, HEAD and the proposed file. The
    // event stands in for the author's run; the placeholder below stays.
    let written = fs::read_to_string(root.join(PROPOSED_FILE)).map_err(|e| e.to_string())?;
    let test_name = written
        .lines()
        .skip_while(|line| line.trim() != "#[test]")
        .find_map(|line| {
            let name = line.trim().strip_prefix("fn ")?;
            Some(name.split('(').next()?.trim().to_string())
        })
        .ok_or_else(|| format!("stub wrote no test function:\n{written}"))?;
    let head = fixture_git_output(root, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    let result = serde_json::json!({
        "schema_version": "0.1",
        "kind": "focused_test_result",
        "attempt_id": attempt.id,
        "head": head,
        "test_file": PROPOSED_FILE,
        "libtest_events": [{"type": "test", "event": "ok", "name": test_name}],
    });
    // Outside the repository so the result is not an edit.
    let result_path = root.with_file_name(format!(
        "{}-result.json",
        root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("fixture")
    ));
    fs::write(&result_path, result.to_string())
        .map_err(|error| format!("write {}: {error}", result_path.display()))?;
    let root_arg = root.display().to_string();
    let result_arg = result_path.display().to_string();
    let continued = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--json",
            "--root",
            &root_arg,
            "--attempt",
            &attempt.id,
            "--phase",
            "after",
            "--test-result",
            &result_arg,
        ],
    )?;
    let _ = fs::remove_file(&result_path);
    let text = combined(&continued);
    assert!(!text.contains("edit_cage_violation"), "{text}");
    let after = manifest(root, &attempt)?;
    assert_eq!(
        after
            .pointer("/after/verdict/status")
            .and_then(Value::as_str),
        Some("compliant"),
        "{after}\n{text}"
    );
    // The cage audit also retains its own ignored target/ripr records.
    let edited: Vec<&str> = after["after"]["verdict"]["changed_paths"]
        .as_array()
        .ok_or("cage verdict omitted changed_paths")?
        .iter()
        .filter_map(Value::as_str)
        .filter(|path| !path.starts_with("target/ripr/"))
        .collect();
    assert_eq!(edited, [PROPOSED_FILE]);
    assert_eq!(
        after["after"]["verdict"]["violations"],
        serde_json::json!([])
    );
    assert_eq!(
        fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?,
        source
    );
    assert!(root.join(PROPOSED_FILE).is_file(), "{}", combined(&output));
    // Cage compliance establishes placement, not a passing test or a complete
    // repair: the author must still fill the placeholder. The real Cargo
    // failure is exercised by agent_stub_compiles' integration-write control.
    let test = fs::read_to_string(root.join(PROPOSED_FILE)).map_err(|e| e.to_string())?;
    assert!(test.contains("todo!("), "{test}");
    Ok(())
}

fn assert_refused_not_started(root: &Path, context: &str, reason: &str) -> Result<(), String> {
    let output = start(root)?;
    let text = combined(&output);
    if output.status.success()
        || !text.contains(NOT_STARTED_TEXT)
        || !text.contains(NO_TEST_ROUTE_CODE)
        || !text.contains(reason)
    {
        return Err(format!("{context}: expected a not-started refusal\n{text}"));
    }
    let attempts = root.join("target/ripr/repair-attempts");
    let published: Vec<String> = fs::read_dir(&attempts)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    if !published.is_empty() {
        return Err(format!(
            "{context}: a refused start published {published:?}"
        ));
    }
    Ok(())
}

#[test]
fn integration_proposal_only_seam_starts_with_the_proposed_file_as_its_cage() -> Result<(), String>
{
    let fixture = fixture("a0-integration")?;
    let attempt = begin(&fixture.root)?;
    let policy = cage_policy(&fixture.root, &attempt)?;
    assert_eq!(
        policy
            .pointer("/selected_target/path")
            .and_then(Value::as_str),
        Some(PROPOSED_FILE),
        "{policy}"
    );
    assert_eq!(
        policy
            .pointer("/allowed_edit_surface")
            .and_then(Value::as_array)
            .map(|surface| surface.iter().filter_map(|rule| rule.get("path")).count()),
        Some(1),
        "the cage must be exactly the proposed file: {policy}"
    );
    assert!(
        !fixture.root.join(PROPOSED_FILE).exists(),
        "starting must not create the proposed file"
    );
    Ok(())
}

#[test]
fn inline_proposal_only_seam_starts_confined_to_its_governed_module() -> Result<(), String> {
    // A private owner has no integration proposal, so the one governed inline
    // module (holding no test) is the only producer-owned target; a test in
    // it would make the start an existing-test repair, not a proposal.
    let source = "fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n".to_string();
    let fixture = fixture_with("a0-inline", &source, false)?;
    let attempt = begin(&fixture.root)?;
    let policy = cage_policy(&fixture.root, &attempt)?;
    assert_eq!(
        policy
            .pointer("/selected_target/path")
            .and_then(Value::as_str),
        Some("src/lib.rs"),
        "{policy}"
    );
    assert_eq!(
        policy.pointer("/inline_test_module_target"),
        Some(&Value::Bool(true)),
        "an inline proposal confines the edit to the governed module: {policy}"
    );
    assert_eq!(
        policy
            .pointer("/new_test_proposal")
            .cloned()
            .unwrap_or(Value::Null),
        serde_json::json!({"kind": "inline_unit", "file": "src/lib.rs"}),
        "the attempt records the inline proposal it follows: {policy}"
    );
    // #13205: the governed module already exists; only the proposed test is
    // missing. The manifest must distinguish these identities.
    let notes: Vec<String> = manifest(&fixture.root, &attempt)?
        .pointer("/limitations")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|note| note.starts_with("target preflight:"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("existing inline test module in `src/lib.rs`")
            && notes[0].contains("at the before phase")
            && notes[0].contains("had not yet been written")
            && !notes[0].contains("proposed test file")
            && !notes[0].contains("--test-result"),
        "{}",
        notes[0]
    );
    Ok(())
}

/// #13205: TOML syntax alone does not establish a Cargo package identity.
/// A rejected manifest must leave no durable started attempt.
#[test]
fn inline_proposal_with_an_invalid_package_identity_leaves_no_attempt() -> Result<(), String> {
    let source = "fn discounted_total(amount: i32) -> i32 {\n    if amount >= 10 { amount - 1 } else { amount }\n}\n#[cfg(test)]\nmod tests {}\n";
    for manifest in [
        "package = 'not-a-table'\n",
        "[package]\nversion = '0.1.0'\n",
        "[package]\nname = 42\n",
        "[package]\nname = ' '\n",
    ] {
        let fixture = fixture_with("preflight-invalid-package", source, false)?;
        write(&fixture.root, "Cargo.toml", manifest)?;
        commit_all(&fixture.root, "invalid package identity")?;
        let output = start(&fixture.root)?;
        let text = combined(&output);
        assert!(!output.status.success(), "{manifest}\n{text}");
        assert!(text.contains("fix Cargo.toml"), "{text}");
        let attempts = fixture.root.join("target/ripr/repair-attempts");
        if attempts.exists() {
            for entry in fs::read_dir(&attempts).map_err(|error| error.to_string())? {
                let entry = entry.map_err(|error| error.to_string())?;
                assert!(
                    !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("repair-attempt-"),
                    "a refused preflight left an attempt: {}",
                    entry.path().display()
                );
            }
        }
    }
    Ok(())
}

/// No producer-owned proposal exists (no tests/ layout, no inline module):
/// the seam stays unstartable.
#[test]
fn seam_without_any_proposal_still_refuses() -> Result<(), String> {
    let fixture = fixture_with("a0-missing", PRICE_FN, false)?;
    assert_refused_not_started(&fixture.root, "no proposal", NO_SAFE_TEST_REASON)
}

const CLONE_LIB: &str = "#[derive(Debug, PartialEq)]\npub struct Ident {\n    pub head: u32,\n    pub tail: Vec<u8>,\n}\n\nimpl Ident {\n    pub fn new(head: u32) -> Self {\n        Ident { head, tail: Vec::new() }\n    }\n\n    pub fn is_inline(&self) -> bool {\n        self.tail.is_empty()\n    }\n}\n\nimpl Clone for Ident {\n    fn clone(&self) -> Self {\n        if self.is_inline() {\n            Ident {\n                head: self.head,\n                tail: Vec::new(),\n            }\n        } else {\n            Ident {\n                head: self.head,\n                tail: self.tail.clone(),\n            }\n        }\n    }\n}\n";

const CLONE_TEST: &str = "use proposal_fixture::Ident;\n\n#[test]\nfn test_new() {\n    let ident = Ident::new(7);\n    assert_eq!(ident.is_inline(), true);\n    assert_eq!(ident, ident.clone());\n}\n";

/// The `field_construction` seam on the first `head: self.head` line of
/// [`CLONE_LIB`], and that 1-based line.
fn clone_head_seam(root: &Path, root_arg: &str) -> Result<(String, u64), String> {
    let line = CLONE_LIB
        .lines()
        .position(|text| text.trim() == "head: self.head,")
        .map(|index| index as u64 + 1)
        .ok_or("fixture has no `head: self.head` line")?;
    let output = run_ripr(
        root,
        &[
            "check",
            "--root",
            root_arg,
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
        ],
    )?;
    if !output.status.success() {
        return Err(format!("repo-exposure failed: {}", combined(&output)));
    }
    let report = stdout_json(&output)?;
    let seam = report
        .pointer("/seams")
        .and_then(Value::as_array)
        .and_then(|seams| {
            seams.iter().find(|seam| {
                seam.get("line").and_then(Value::as_u64) == Some(line)
                    && seam.get("kind").and_then(Value::as_str) == Some("field_construction")
            })
        })
        .and_then(|seam| seam.get("seam_id").and_then(Value::as_str))
        .ok_or_else(|| format!("no field_construction seam on line {line}: {report}"))?;
    Ok((seam.to_owned(), line))
}

/// #19156: a `tests/` file already calls the owner, so "found no test in
/// `tests/`" is not why the start is refused. The refusal names the check the
/// route still needs and the calling test, and does not pre-fill a stub
/// command that would itself refuse (the changed field sits in a branch
/// literal).
#[test]
fn refusal_beside_a_calling_test_names_the_missing_check_not_a_missing_file() -> Result<(), String>
{
    let fixture = fixture_with("calling-test-refusal", CLONE_LIB, false)?;
    write(&fixture.root, "tests/test_ident.rs", CLONE_TEST)?;
    commit_all(&fixture.root, "calling test")?;
    let root_arg = fixture.root.display().to_string();
    let (seam, line) = clone_head_seam(&fixture.root, &root_arg)?;
    let output = run_ripr(
        &fixture.root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            &seam,
            "--phase",
            "before",
        ],
    )?;
    let text = combined(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains(NOT_STARTED_TEXT), "{text}");
    assert!(text.contains(NO_TEST_ROUTE_CODE), "{text}");
    assert!(
        text.contains(&format!("the change at `src/lib.rs:{line}`: it cannot shape the test yet: it still needs a test assertion that checks the changed field value.")),
        "{text}"
    );
    assert!(
        text.contains("Write the test by hand beside `test_new` (tests/test_ident.rs:4), which already calls this code; no repair attempt was started."),
        "{text}"
    );
    assert!(!text.contains(NO_SAFE_TEST_REASON), "{text}");
    assert!(!text.contains("ripr agent stub"), "{text}");
    // The command the old text pre-filled refuses for this seam.
    let stub = run_ripr(
        &fixture.root,
        &["agent", "stub", "--root", &root_arg, "--seam-id", &seam],
    )?;
    let stub_text = combined(&stub);
    assert!(!stub.status.success(), "{stub_text}");
    assert!(stub_text.contains("field_not_returned"), "{stub_text}");
    Ok(())
}

/// The control for the test above: the same library with no test that calls
/// the owner keeps the layout sentence, whatever the readiness still needs.
#[test]
fn refusal_without_a_calling_test_keeps_the_layout_reason() -> Result<(), String> {
    let fixture = fixture_with("no-calling-test-refusal", CLONE_LIB, true)?;
    let root_arg = fixture.root.display().to_string();
    let (seam, _) = clone_head_seam(&fixture.root, &root_arg)?;
    let output = run_ripr(
        &fixture.root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            &seam,
            "--phase",
            "before",
        ],
    )?;
    let text = combined(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains(NO_TEST_ROUTE_CODE), "{text}");
    // Since #18665 the layout sentence for a library whose owner `tests/`
    // cannot be shown to import is this one, not `NO_SAFE_TEST_REASON`.
    assert!(
        text.contains("cannot confirm that a file in `tests/` can import its owner"),
        "{text}"
    );
    assert!(!text.contains("it still needs"), "{text}");
    assert!(!text.contains("which already calls this code"), "{text}");
    Ok(())
}

const GUARDED_SHIPPING_LIB: &str = "pub const FREE_OVER_CENTS: u32 = 5_000;\n\npub fn shipping_cost(weight_g: u32, order_cents: u32, express: bool) -> u32 {\n    if order_cents >= FREE_OVER_CENTS && !express {\n        return 0;\n    }\n    if express { weight_g * 2 } else { weight_g }\n}\n";

const GUARDED_SHIPPING_TEST: &str = "use proposal_fixture::shipping_cost;\n\n#[test]\nfn express_orders() {\n    assert_eq!(shipping_cost(100, 5000, true), 200);\n    assert_eq!(shipping_cost(100, 4999, true), 200);\n}\n";

/// #19167 review: the calling test passes `express = true` at 5000 and 4999,
/// so it never reaches the free-shipping comparison. The refusal asks for an
/// input that reaches the change, not for an assertion on those calls.
#[test]
fn refusal_beside_a_test_that_misses_the_guard_asks_for_a_reaching_input() -> Result<(), String> {
    let fixture = fixture_with("guard-missed-refusal", GUARDED_SHIPPING_LIB, false)?;
    write(&fixture.root, "tests/shipping.rs", GUARDED_SHIPPING_TEST)?;
    commit_all(&fixture.root, "calling test")?;
    let root_arg = fixture.root.display().to_string();
    let output = run_ripr(
        &fixture.root,
        &[
            "check",
            "--root",
            &root_arg,
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
        ],
    )?;
    if !output.status.success() {
        return Err(format!("repo-exposure failed: {}", combined(&output)));
    }
    let report = stdout_json(&output)?;
    let seam = report
        .pointer("/seams")
        .and_then(Value::as_array)
        .and_then(|seams| {
            seams.iter().find(|seam| {
                seam.get("kind").and_then(Value::as_str) == Some("predicate_boundary")
                    && seam.get("expression").and_then(Value::as_str)
                        == Some("order_cents >= FREE_OVER_CENTS")
            })
        })
        .ok_or_else(|| format!("no comparison seam: {report}"))?;
    assert_eq!(
        seam.get("grip_class").and_then(Value::as_str),
        Some("activation_unknown"),
        "premise: the calls miss the guard: {seam}"
    );
    let seam_id = seam
        .get("seam_id")
        .and_then(Value::as_str)
        .ok_or("seam has no id")?;
    let output = run_ripr(
        &fixture.root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            seam_id,
            "--phase",
            "before",
        ],
    )?;
    let text = combined(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains(NO_TEST_ROUTE_CODE), "{text}");
    assert!(
        text.contains("it still needs a test input that reaches the changed code."),
        "{text}"
    );
    assert!(!text.contains("it still needs a test assertion"), "{text}");
    Ok(())
}

/// An exact boundary whose two operators return the same value cannot be
/// offered as a fallback after admission refused the missing test target.
#[test]
fn missing_test_target_omits_a_known_indistinguishable_starter() -> Result<(), String> {
    for (result, refused) in [(120, true), (121, false)] {
        let source = format!(
            "pub fn cap(x: u32) -> u32 {{\n    if x > 120 {{ {result} }} else {{ x }}\n}}\n"
        );
        let fixture = fixture_with("same-boundary-repair", &source, false)?;
        let output = start(&fixture.root)?;
        let text = combined(&output);
        if output.status.success()
            || !text.contains(NO_TEST_ROUTE_CODE)
            || !text.contains(NOT_STARTED_TEXT)
            || text.contains("same value with both comparison operators") != refused
            || text.contains("if you find an input or observable side effect") != refused
            || text.contains("ripr agent stub") == refused
            || fs::read_to_string(fixture.root.join("src/lib.rs")).map_err(|e| e.to_string())?
                != source
        {
            return Err(format!(
                "unexpected refusal or workspace write for {result}: {text}"
            ));
        }
    }
    Ok(())
}

/// Two governed inline test modules: the insertion anchor is ambiguous, so the
/// producer admits nothing and the start still refuses.
#[test]
fn ambiguous_inline_modules_still_refuse() -> Result<(), String> {
    let source = "fn discounted_total(amount: i32) -> i32 {\n    if amount >= 10 {\n        amount - 1\n    } else {\n        amount\n    }\n}\n\n#[cfg(test)]\nmod first {\n    #[test]\n    fn a() {}\n}\n\n#[cfg(test)]\nmod second {\n    #[test]\n    fn b() {}\n}\n".to_string();
    let fixture = fixture_with("a0-ambiguous", &source, false)?;
    assert_refused_not_started(&fixture.root, "ambiguous modules", AMBIGUOUS_MODULES_REASON)
}

/// The integration proposal's collision rule: when both candidate files
/// already exist the producer admits nothing.
#[test]
fn colliding_integration_files_still_refuse() -> Result<(), String> {
    let fixture = fixture("a0-collision")?;
    write(
        &fixture.root,
        "tests/discounted_total.rs",
        "#[test]\nfn other() {}\n",
    )?;
    write(
        &fixture.root,
        "tests/discounted_total_boundary.rs",
        "#[test]\nfn other() {}\n",
    )?;
    commit_all(&fixture.root, "both candidates exist")?;
    assert_refused_not_started(&fixture.root, "file collision", NO_SAFE_TEST_REASON)
}

/// One pre-existing integration file takes only the first candidate name: the
/// producer proposes the other, so the seam still starts, with the unused file
/// as its target and the existing file untouched.
#[test]
fn one_existing_integration_file_proposes_the_other_candidate() -> Result<(), String> {
    let fixture = fixture("a0-one-existing")?;
    write(
        &fixture.root,
        "tests/discounted_total.rs",
        "#[test]\nfn other() {}\n",
    )?;
    commit_all(&fixture.root, "first candidate exists")?;
    let attempt = begin(&fixture.root)?;
    let policy = cage_policy(&fixture.root, &attempt)?;
    assert_eq!(
        policy
            .pointer("/selected_target/path")
            .and_then(Value::as_str),
        Some("tests/discounted_total_boundary.rs"),
        "{policy}"
    );
    Ok(())
}
/// Compare the read-only preflight's name admission with Cargo itself, using
/// an explicit library name so target-name defaults do not constrain the package.
#[test]
fn package_name_preflight_agrees_with_cargo_metadata() -> Result<(), String> {
    let source = "fn discounted_total(amount: i32) -> i32 { if amount >= 10 { amount - 1 } else { amount } }\n#[cfg(test)]\nmod tests {}\n";
    for (name, accepted) in [
        ("a", true),
        ("_", true),
        ("a-b_9", true),
        (
            "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklm",
            true,
        ),
        ("é", true),
        ("a\u{301}", true),
        ("type", true),
        ("nul", true),
        ("", false),
        (" ", false),
        ("a b", false),
        ("1a", false),
        ("-a", false),
        ("a.b", false),
        ("a/b", false),
        ("a::b", false),
        ("a¼", false),
        ("Ⓐ", false),
        ("\u{301}a", false),
    ] {
        let fixture = fixture_with("cargo-name-oracle", source, false)?;
        let manifest = format!(
            "[package]\nname = {}\nversion = '0.1.0'\nedition = '2024'\n[lib]\nname = 'proposal_fixture'\n[workspace]\n",
            serde_json::to_string(name).map_err(|e| e.to_string())?
        );
        write(&fixture.root, "Cargo.toml", &manifest)?;
        commit_all(&fixture.root, "name oracle")?;
        let cargo = Command::new(env!("CARGO"))
            .current_dir(&fixture.root)
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        assert_eq!(
            cargo.status.success(),
            accepted,
            "Cargo oracle for {name:?}: {}",
            combined(&cargo)
        );
        let output = start(&fixture.root)?;
        assert_eq!(
            output.status.success(),
            accepted,
            "preflight for {name:?}: {}",
            combined(&output)
        );
        let text = combined(&output);
        if accepted {
            assert!(
                !text.contains("must be a valid Cargo package name"),
                "an accepted name must not print the package refusal: {text}"
            );
        } else {
            assert!(
                text.contains("`package.name` must be a valid Cargo package name"),
                "a rejected name must name the package diagnostic: {text}"
            );
            let attempts = fixture.root.join("target/ripr/repair-attempts");
            let published: Vec<String> = fs::read_dir(&attempts)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .filter(|name| !name.starts_with('.'))
                        .collect()
                })
                .unwrap_or_default();
            assert!(
                published.is_empty(),
                "a rejected name must leave no durable attempt: {published:?}"
            );
        }
    }
    Ok(())
}

const PRIVATE_DISCOUNT_FN: &str = "pub(crate) fn discount(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";

/// #15279: a seam in a private module has no place in `tests/`, which links
/// the library from outside. The refusal must not send the reader there; it
/// names the crate's own out-of-line test module and keeps the stub route.
#[test]
fn private_owner_refusal_names_the_in_crate_test_module_not_tests_dir() -> Result<(), String> {
    let lib = "mod pricing;\n\npub fn public_total() {}\n\n#[cfg(test)]\nmod tests;\n";
    let fixture = fixture_with("a0-private-owner", lib, true)?;
    write(&fixture.root, "src/pricing.rs", PRIVATE_DISCOUNT_FN)?;
    write(
        &fixture.root,
        "src/tests.rs",
        "use crate::pricing::discount;\n\n#[test]\nfn discounts() {\n    assert!(discount(5, 10) <= 5);\n}\n",
    )?;
    commit_all(&fixture.root, "private owner")?;
    let output = start(&fixture.root)?;
    let text = combined(&output);
    if output.status.success()
        || !text.contains(NO_TEST_ROUTE_CODE)
        || !text.contains("src/pricing.rs:")
    {
        return Err(format!("expected a no-test-route refusal\n{text}"));
    }
    if text.contains("by hand in a file in `tests/`") || text.contains("safely add to") {
        return Err(format!("private owner was sent to `tests/`\n{text}"));
    }
    if !text.contains("`src/tests.rs`")
        || !text.contains("ripr agent stub")
        || !text.contains("cannot confirm that a file in `tests/` can import its owner")
    {
        return Err(format!(
            "refusal names neither `src/tests.rs` nor the stub\n{text}"
        ));
    }
    Ok(())
}
