//! A long-lived editor session against a fresh one, over the real wire.
//!
//! The server keeps state between refreshes: the committed snapshot, the
//! refresh generation, the bytes it consumed, and the on-disk caches. None of
//! that may change what it reports. Each case edits a workspace outside the
//! editor, tells a running session through `workspace/didChangeWatchedFiles`,
//! and compares what that session serves with what a server started
//! afterwards on the same bytes, with its own empty cache directory, serves.
//!
//! The oracle is the pull report (`workspace/diagnostic`): it is the complete
//! served set of the committed snapshot, so no publish has to be awaited or
//! counted. Members that name the refresh attempt are excluded from the
//! comparison, by name: `resultId`, `snapshot_id`, `generated_at`, and the two
//! identities derived from the attempt, `snapshot_profile_budget_identity`
//! and `complete_evidence_identity`. The budget outcome itself is compared
//! through its counts and byte totals in the workspace status.
//!
//! The cases pin three ways the two sessions used to disagree:
//!
//! 1. the byte budget counted the `snapshot:<generation>` text stamped into
//!    every seam diagnostic, so a session ten refreshes old served one
//!    diagnostic fewer than a fresh one;
//! 2. a full refresh ordered the finding on the changed line after the
//!    repository seam inventory and cut it at the byte limit, while the
//!    interactive refresh of the same workspace served it;
//! 3. a clean Python or TypeScript file rewritten outside the editor
//!    scheduled no refresh, so the session kept its clean result while a
//!    fresh one reported the gap.
//!
//! Static classes only; no runtime mutation outcome is claimed.

use super::{
    ANALYSIS_TIMEOUT, CompatFixtureRoot, LspSession, editor_file_uri, execute_compat_command,
    expect_result, run_compat_git, shutdown_exit_and_wait, unique_compat_fixture_root,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Enough unexercised comparisons that the seam inventory alone overflows the
/// default 64 KiB delivery budget.
const SEAM_MODULES: usize = 72;

struct Workspace {
    owned: CompatFixtureRoot,
    next_cache: u32,
}

impl Workspace {
    fn root(&self) -> PathBuf {
        self.owned.path.join("repo")
    }

    /// A cache directory no session has used.
    fn fresh_cache(&mut self) -> Result<String, String> {
        self.next_cache += 1;
        let path = self.owned.path.join(format!("cache-{}", self.next_cache));
        path.to_str()
            .map(str::to_string)
            .ok_or_else(|| format!("cache path is not UTF-8: {}", path.display()))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let path = self.root().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
        }
        std::fs::write(&path, content).map_err(|err| format!("write {relative} failed: {err}"))
    }

    fn read(&self, relative: &str) -> Result<String, String> {
        std::fs::read_to_string(self.root().join(relative))
            .map_err(|err| format!("read {relative} failed: {err}"))
    }

    fn uri(&self, relative: &str) -> Result<String, String> {
        editor_file_uri(&self.root().join(relative))
    }

    fn commit_base(&self) -> Result<(), String> {
        let root = self.root();
        run_compat_git(&root, &["init", "-q", "-b", "main"])?;
        run_compat_git(&root, &["config", "user.email", "ripr@example.invalid"])?;
        run_compat_git(&root, &["config", "user.name", "RIPR Test"])?;
        run_compat_git(&root, &["config", "core.autocrlf", "false"])?;
        std::fs::write(root.join(".git/info/exclude"), "/target/\n")
            .map_err(|err| format!("write git exclude failed: {err}"))?;
        run_compat_git(&root, &["add", "-A"])?;
        run_compat_git(&root, &["commit", "-q", "-m", "base"])
    }
}

fn module_source(index: usize, operator: &str) -> String {
    format!(
        "pub fn gate{index}(amount: u64) -> bool {{\n    amount {operator} {}\n}}\n",
        100 + index
    )
}

/// A crate whose seam inventory is larger than the delivery budget: one
/// comparison per module, and a single test that pins only the first.
fn seam_heavy_rust_workspace(label: &str) -> Result<Workspace, String> {
    let workspace = Workspace {
        owned: unique_compat_fixture_root(label)?,
        next_cache: 0,
    };
    let mut lib = String::new();
    for index in 0..SEAM_MODULES {
        lib.push_str(&format!("mod part{index};\npub use part{index}::*;\n"));
        workspace.write(&format!("src/part{index}.rs"), &module_source(index, ">"))?;
    }
    workspace.write("src/lib.rs", &lib)?;
    workspace.write(
        "tests/case.rs",
        "use lsp_differential_subject::*;\n\n#[test]\nfn gate0_far_from_the_boundary() {\n    assert!(gate0(900));\n}\n",
    )?;
    workspace.write(
        "Cargo.toml",
        "[package]\nname = \"lsp-differential-subject\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    workspace.commit_base()?;
    Ok(workspace)
}

/// A copy of a shipped example project, committed as its own base.
fn example_workspace(example: &str) -> Result<Workspace, String> {
    fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
        std::fs::create_dir_all(to)
            .map_err(|err| format!("create {} failed: {err}", to.display()))?;
        let entries = std::fs::read_dir(from)
            .map_err(|err| format!("read {} failed: {err}", from.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("read {} failed: {err}", from.display()))?;
            let kind = entry
                .file_type()
                .map_err(|err| format!("stat {:?} failed: {err}", entry.path()))?;
            if kind.is_dir() {
                copy_tree(&entry.path(), &to.join(entry.file_name()))?;
            } else if kind.is_file() {
                std::fs::copy(entry.path(), to.join(entry.file_name()))
                    .map_err(|err| format!("copy {:?} failed: {err}", entry.path()))?;
            }
        }
        Ok(())
    }
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(example)
        .join("project");
    if !project.is_dir() {
        return Err(format!("example project {} is missing", project.display()));
    }
    let workspace = Workspace {
        owned: unique_compat_fixture_root(example)?,
        next_cache: 0,
    };
    copy_tree(&project, &workspace.root())?;
    workspace.commit_base()?;
    Ok(workspace)
}

/// A pull-diagnostics session on `root` with its own cache directory.
fn start_session(root: &Path, cache: &str) -> Result<LspSession, String> {
    let mut session = LspSession::spawn_with_env(&[("RIPR_CACHE_DIR", cache)])?;
    let initialize = session.request(
        "initialize",
        json!({
            "processId": null,
            "rootUri": editor_file_uri(root)?,
            "initializationOptions": {
                "baseRef": "HEAD",
                "checkMode": "draft",
                "diagnosticProfile": "full"
            },
            "capabilities": { "textDocument": { "diagnostic": {} } },
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(json!({})))?;
    Ok(session)
}

fn status(session: &mut LspSession) -> Result<Value, String> {
    execute_compat_command(session, "ripr.collectWorkspaceStatus")
}

fn status_text<'a>(status: &'a Value, pointer: &str) -> &'a str {
    status
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Await the explicit analysis on the saved workspace. The reported run can
/// be limited when a collected Python doctest yields opaque evidence.
fn explicit_refresh(session: &mut LspSession) -> Result<Value, String> {
    let response = session.request_with_timeout(
        "workspace/executeCommand",
        json!({"command": "ripr.refresh", "arguments": []}),
        ANALYSIS_TIMEOUT,
    )?;
    expect_result(&response, "ripr.refresh")?;
    let status = status(session)?;
    if status_text(&status, "/analysis_status/reason") != "explicit_refresh" {
        return Err(format!("expected the explicit refresh to commit: {status}"));
    }
    Ok(status)
}

/// Require the committed snapshot to be a full one for the inventory and
/// delivery-budget differential tests.
fn full_refresh(session: &mut LspSession) -> Result<Value, String> {
    let status = explicit_refresh(session)?;
    if status_text(&status, "/run_status") != "full" {
        return Err(format!(
            "fixture: the explicit refresh must commit a full snapshot, status: {status}"
        ));
    }
    Ok(status)
}

/// Poll the status until a refresh other than `previous_attempt` has
/// committed for `reason`. Used for refreshes no request answers.
fn await_refresh(
    session: &mut LspSession,
    previous_attempt: &str,
    reason: &str,
) -> Result<Value, String> {
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    loop {
        let status = status(session)?;
        let attempt = status_text(&status, "/analysis_status/attempt_id");
        let settled = status.pointer("/analysis_status/pending") == Some(&Value::Bool(false))
            && status_text(&status, "/analysis_status/state") == "succeeded";
        if settled && attempt != previous_attempt {
            if status_text(&status, "/analysis_status/reason") != reason {
                return Err(format!(
                    "expected a refresh for `{reason}` after attempt {previous_attempt}, status: {status}"
                ));
            }
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "no refresh for `{reason}` committed after attempt {previous_attempt} within {ANALYSIS_TIMEOUT:?}; status: {status}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn notify_changed(session: &mut LspSession, uris: &[String]) -> Result<(), String> {
    let changes: Vec<Value> = uris
        .iter()
        .map(|uri| json!({"uri": uri, "type": 2}))
        .collect();
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(json!({ "changes": changes })),
    )
}

fn strip_attempt_identity(value: &mut Value) {
    match value {
        Value::Object(members) => {
            for name in [
                "resultId",
                "snapshot_id",
                "complete_evidence_identity",
                "generated_at",
                "snapshot_profile_budget_identity",
            ] {
                members.remove(name);
            }
            members.values_mut().for_each(strip_attempt_identity);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_attempt_identity),
        _ => {}
    }
}

/// The served diagnostics of the committed snapshot, by document, with the
/// attempt-naming members removed and documents without diagnostics dropped.
fn served(session: &mut LspSession) -> Result<Vec<(String, Vec<Value>)>, String> {
    let response = session.request_with_timeout(
        "workspace/diagnostic",
        json!({"previousResultIds": []}),
        ANALYSIS_TIMEOUT,
    )?;
    let items = expect_result(&response, "workspace/diagnostic")?
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("workspace/diagnostic carries no items: {response}"))?;
    let mut documents = Vec::new();
    for item in items {
        let uri = item
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("workspace report item has no uri: {item}"))?;
        let mut diagnostics = item
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        diagnostics.iter_mut().for_each(strip_attempt_identity);
        if !diagnostics.is_empty() {
            documents.push((uri.to_string(), diagnostics));
        }
    }
    documents.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(documents)
}

fn is_finding(diagnostic: &Value) -> bool {
    diagnostic
        .pointer("/data/finding_id")
        .is_some_and(Value::is_string)
        && diagnostic.pointer("/data/seam_id").is_none()
}

fn is_seam(diagnostic: &Value) -> bool {
    diagnostic
        .pointer("/data/seam_id")
        .is_some_and(Value::is_string)
}

fn count(served: &[(String, Vec<Value>)], keep: fn(&Value) -> bool) -> usize {
    served
        .iter()
        .flat_map(|(_, diagnostics)| diagnostics)
        .filter(|diagnostic| keep(diagnostic))
        .count()
}

/// The first document or diagnostic on which two served sets differ.
fn first_difference(
    fresh: &[(String, Vec<Value>)],
    aged: &[(String, Vec<Value>)],
) -> Option<String> {
    let summary = |diagnostics: &[Value]| {
        diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic
                    .pointer("/data/diagnostic_id")
                    .or_else(|| diagnostic.get("code"))
                    .map_or_else(|| "?".to_string(), Value::to_string)
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    for index in 0..fresh.len().max(aged.len()) {
        match (fresh.get(index), aged.get(index)) {
            (Some(left), Some(right)) if left == right => {}
            (left, right) => {
                // Name the first diagnostic that differs when the two
                // documents list the same ones.
                let pair = left.zip(right).and_then(|((_, fresh), (_, aged))| {
                    fresh
                        .iter()
                        .zip(aged)
                        .find(|(fresh, aged)| fresh != aged)
                        .map(|(fresh, aged)| {
                            format!("; first differing pair: {fresh} against {aged}")
                        })
                });
                return Some(format!(
                    "fresh session serves {:?} [{}], long-lived session serves {:?} [{}]{}",
                    left.map(|(uri, _)| uri),
                    left.map_or_else(String::new, |(_, diagnostics)| summary(diagnostics)),
                    right.map(|(uri, _)| uri),
                    right.map_or_else(String::new, |(_, diagnostics)| summary(diagnostics)),
                    pair.unwrap_or_default(),
                ));
            }
        }
    }
    None
}

fn refresh_generation(status: &Value) -> Result<u64, String> {
    status_text(status, "/analysis_status/last_success_snapshot_id")
        .strip_prefix("snapshot:")
        .and_then(|generation| generation.parse().ok())
        .ok_or_else(|| format!("status names no snapshot generation: {status}"))
}

/// Cases 1 and 2. A session that has refreshed past its tenth generation
/// serves exactly what a fresh session serves, after every external edit, and
/// the finding on the changed line is in both.
#[test]
fn long_lived_session_serves_what_a_fresh_session_serves() -> Result<(), String> {
    let mut workspace = seam_heavy_rust_workspace("differential-aged")?;
    let root = workspace.root();
    let aged_cache = workspace.fresh_cache()?;
    let mut aged = start_session(&root, &aged_cache)?;
    let mut aged_status = full_refresh(&mut aged)?;
    let mut compared = 0usize;
    let mut step = 0usize;
    // Until the session is past `snapshot:10`, and at least four edits.
    while step < 4 || refresh_generation(&aged_status)? < 10 {
        if step >= SEAM_MODULES {
            return Err(format!(
                "fixture: the session never reached its tenth refresh; status: {aged_status}"
            ));
        }
        // One changed module at a time: the previous one goes back to its
        // committed bytes, so a single finding competes with the inventory.
        let relative = format!("src/part{step}.rs");
        let mut changed = vec![workspace.uri(&relative)?];
        workspace.write(&relative, &module_source(step, ">="))?;
        if let Some(previous) = step.checked_sub(1) {
            let previous_relative = format!("src/part{previous}.rs");
            workspace.write(&previous_relative, &module_source(previous, ">"))?;
            changed.push(workspace.uri(&previous_relative)?);
        }
        let before = status_text(&aged_status, "/analysis_status/attempt_id").to_string();
        notify_changed(&mut aged, &changed)?;
        // The watched-file refresh is interactive and defers the inventory.
        // Let it commit before the full refresh, or it would replace it.
        await_refresh(&mut aged, &before, "watched_input")?;
        aged_status = full_refresh(&mut aged)?;
        let aged_served = served(&mut aged)?;

        let fresh_cache = workspace.fresh_cache()?;
        let mut fresh = start_session(&root, &fresh_cache)?;
        let fresh_status = full_refresh(&mut fresh)?;
        let fresh_served = served(&mut fresh)?;
        shutdown_exit_and_wait(&mut fresh)?;

        // Fixture: the budget is under pressure, so selection is exercised.
        let omitted = fresh_status
            .pointer("/diagnostic_budget/omitted_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if omitted == 0 || count(&fresh_served, is_seam) == 0 {
            return Err(format!(
                "fixture: the seam inventory must overflow the delivery budget, status: {fresh_status}"
            ));
        }
        // Case 2: the finding on the line just changed is served under a
        // full refresh, although the inventory overflows the budget.
        let changed_uri = workspace.uri(&relative)?;
        let finding_served = fresh_served
            .iter()
            .filter(|(uri, _)| super::same_fixture_file_uri(uri, &changed_uri))
            .flat_map(|(_, diagnostics)| diagnostics)
            .any(is_finding);
        if !finding_served {
            return Err(format!(
                "step {step}: a full refresh must serve the finding on the changed line of {relative}; \
                 {} findings and {} seam rows were served, {omitted} diagnostics omitted",
                count(&fresh_served, is_finding),
                count(&fresh_served, is_seam),
            ));
        }
        // Case 1 and the general claim: the two sessions agree exactly.
        if let Some(difference) = first_difference(&fresh_served, &aged_served) {
            return Err(format!(
                "step {step}: a session at {} differs from a fresh session at {}: {difference}",
                status_text(&aged_status, "/analysis_status/last_success_snapshot_id"),
                status_text(&fresh_status, "/analysis_status/last_success_snapshot_id"),
            ));
        }
        for pointer in [
            "/diagnostic_budget/complete_bytes",
            "/diagnostic_budget/selected_bytes",
            "/diagnostic_budget/selected_count",
            "/diagnostic_budget/omitted_count",
            "/diagnostics",
        ] {
            if aged_status.pointer(pointer) != fresh_status.pointer(pointer) {
                return Err(format!(
                    "step {step}: status `{pointer}` is {:?} in the long-lived session and {:?} in a fresh one",
                    aged_status.pointer(pointer),
                    fresh_status.pointer(pointer),
                ));
            }
        }
        compared += 1;
        step += 1;
    }
    if compared < 4 {
        return Err(format!("only {compared} states were compared"));
    }
    shutdown_exit_and_wait(&mut aged)
}

/// #13754. `ripr lsp` keeps two per-file readings of the test-style pass
/// between saves: the name scopes around each test of a file that renames an
/// import, and a file's `use .. as test` import. A session that saves such a
/// file through several texts, returns to earlier texts, and refreshes over
/// unchanged test bytes in between serves what a fresh session serves at
/// every step. Both readings decide what is served here: repointing the
/// renamed import changes the report, and so does repointing the `test`
/// alias from the workspace's wrapper macro to a name that is not one.
#[test]
fn warm_saves_follow_a_renamed_import_and_a_test_alias() -> Result<(), String> {
    const EDGE: &str = "tests/edge.rs";
    const LIB: &str = "src/lib.rs";
    const CALLS_GATE: &str =
        "use read_gate::gate as dt;\n\n#[test]\nfn boundary() {\n    assert_eq!(dt(10), 1);\n}\n";
    let calls_other = CALLS_GATE.replace("read_gate::gate as dt", "read_gate::other as dt");
    // `#[self::test]` is a test only while the file's `test` alias names the
    // workspace's own test-wrapping attribute macro.
    let wrapped = CALLS_GATE
        .replace("#[test]", "#[self::test]")
        .replace(";\n\n", ";\nuse read_gate::wrapped as test;\n\n");
    let unwrapped = wrapped.replace("read_gate::wrapped as test", "read_gate::absent as test");
    let lib = |pulse: usize| {
        format!(
            "pub fn gate(input: u32) -> u32 {{\n    if input >= 10 {{ 1 }} else {{ 0 }}\n}}\npub fn other(input: u32) -> u32 {{\n    input\n}}\n#[proc_macro_attribute]\npub fn wrapped(_attr: TokenStream, item: TokenStream) -> TokenStream {{\n    item\n}}\n#[cfg(test)]\nmod unit {{\n    #[test]\n    fn runs() {{}}\n}}\n// pulse {pulse}\n"
        )
    };
    let mut ws = Workspace {
        owned: unique_compat_fixture_root("warm-renamed-import")?,
        next_cache: 0,
    };
    ws.write(
        "Cargo.toml",
        "[package]\nname = \"read_gate\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    ws.write(LIB, &lib(0).replace(">= 10", "> 10"))?;
    ws.write(EDGE, CALLS_GATE)?;
    ws.commit_base()?;
    ws.write(LIB, &lib(0))?;
    let owner = ws.uri(LIB)?;
    let edge = ws.uri(EDGE)?;
    let open = |session: &mut LspSession, uri: &str, text: &str| {
        session.notify(
            "textDocument/didOpen",
            Some(json!({"textDocument": {
                "uri": uri, "languageId": "rust", "version": 1, "text": text
            }})),
        )
    };
    let live_cache = ws.fresh_cache()?;
    let mut live = start_session(&ws.root(), &live_cache)?;
    open(&mut live, &owner, &lib(0))?;
    let mut current = await_refresh(&mut live, "", "did_open")?;
    let mut generation = refresh_generation(&current)?;
    // A pulse edits only a comment of the owner file, so the refresh after
    // it reads test bytes the session has already read.
    let steps = [
        (CALLS_GATE, 0),
        (CALLS_GATE, 1),
        (calls_other.as_str(), 1),
        (calls_other.as_str(), 2),
        (CALLS_GATE, 2),
        (wrapped.as_str(), 2),
        (wrapped.as_str(), 3),
        (unwrapped.as_str(), 3),
        (unwrapped.as_str(), 4),
        (wrapped.as_str(), 4),
    ];
    let mut prior = steps[0];
    let mut version = 1;
    type Report = Vec<(String, Vec<Value>)>;
    let mut served_by_text: Vec<(&str, Report)> = Vec::new();
    for (step, (text, pulse)) in steps.into_iter().enumerate() {
        let source = lib(pulse);
        if step > 0 {
            if step == 1 {
                open(&mut live, &edge, CALLS_GATE)?;
                assert_eq!(refresh_generation(&status(&mut live)?)?, generation);
            }
            let (path, uri, saved) = if prior.0 == text {
                assert_ne!(prior.1, pulse, "fixture: step {step} changes nothing");
                (LIB, &owner, source.as_str())
            } else {
                assert_eq!(prior.1, pulse, "fixture: step {step} changes two files");
                (EDGE, &edge, text)
            };
            assert_ne!(ws.read(path)?, saved);
            version += 1;
            live.notify(
                "textDocument/didChange",
                Some(json!({
                    "textDocument": {"uri": uri, "version": version},
                    "contentChanges": [{"text": saved}]
                })),
            )?;
            ws.write(path, saved)?;
            live.notify(
                "textDocument/didSave",
                Some(json!({"textDocument": {"uri": uri}})),
            )?;
            current = await_refresh(
                &mut live,
                status_text(&current, "/analysis_status/attempt_id"),
                "did_save",
            )?;
            let next = refresh_generation(&current)?;
            assert!(next > generation, "step {step} committed no new snapshot");
            generation = next;
        }
        prior = (text, pulse);
        assert_eq!(ws.read(EDGE)?, text);
        assert_eq!(ws.read(LIB)?, source);
        let live_served = served(&mut live)?;

        let mut fresh = start_session(&ws.root(), &ws.fresh_cache()?)?;
        open(&mut fresh, &owner, &source)?;
        let fresh_status = await_refresh(&mut fresh, "", "did_open")?;
        let fresh_served = served(&mut fresh)?;
        shutdown_exit_and_wait(&mut fresh)?;
        assert_eq!(
            status_text(&current, "/run_status"),
            status_text(&fresh_status, "/run_status"),
            "step {step}"
        );
        if count(&fresh_served, is_finding) != 1 {
            return Err(format!(
                "fixture: step {step} must serve the one finding on the changed predicate, served: {fresh_served:?}"
            ));
        }
        if let Some(difference) = first_difference(&fresh_served, &live_served) {
            return Err(format!("step {step}: {difference}"));
        }
        // The same test text gives the same report whatever was saved in
        // between: the owner's comment is not in any diagnostic.
        match served_by_text.iter().find(|(known, _)| *known == text) {
            Some((_, earlier)) => assert_eq!(earlier, &fresh_served, "step {step}"),
            None => served_by_text.push((text, fresh_served)),
        }
    }
    // Fixture: both readings are read. Pointing the renamed import at
    // another function, and the `test` alias at a name that is no wrapper
    // macro, each change what is reported for the changed predicate.
    assert_eq!(served_by_text.len(), 4);
    assert_ne!(
        served_by_text[0].1, served_by_text[1].1,
        "fixture: the renamed import's target must change the report"
    );
    assert_ne!(
        served_by_text[2].1, served_by_text[3].1,
        "fixture: the test alias's target must change the report"
    );
    shutdown_exit_and_wait(&mut live)
}

/// Case 3, and its Rust control. A clean source rewritten outside the editor
/// refreshes on the watched-file event alone, in every analyzed language, and
/// the session then serves what a fresh session serves.
#[test]
fn external_rewrite_of_a_clean_source_refreshes_in_every_language() -> Result<(), String> {
    for (example, relative) in [
        ("rust-discount-threshold", "src/lib.rs"),
        ("python-bulk-discount", "pricing/core.py"),
        ("typescript-discount-threshold", "src/pricing.ts"),
    ] {
        let mut workspace = example_workspace(example)?;
        let root = workspace.root();
        let cache = workspace.fresh_cache()?;
        let mut session = start_session(&root, &cache)?;
        let clean = full_refresh(&mut session)?;
        let served_clean = served(&mut session)?;
        if count(&served_clean, is_finding) != 0 {
            return Err(format!(
                "fixture: {example} must start without findings, served {served_clean:?}"
            ));
        }

        let original = workspace.read(relative)?;
        if !original.contains(">=") {
            return Err(format!("fixture: {example}/{relative} has no `>=` to move"));
        }
        workspace.write(relative, &original.replacen(">=", ">", 1))?;
        let before = status_text(&clean, "/analysis_status/attempt_id").to_string();
        // No refresh request follows: the event alone must schedule one.
        notify_changed(&mut session, &[workspace.uri(relative)?])?;
        await_refresh(&mut session, &before, "watched_input").map_err(|err| {
            format!("{example}: an external rewrite of {relative} scheduled no refresh: {err}")
        })?;
        let after_event: Vec<Value> = served(&mut session)?
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .collect();

        let fresh_cache = workspace.fresh_cache()?;
        let mut fresh = start_session(&root, &fresh_cache)?;
        full_refresh(&mut fresh)?;
        let fresh_findings: Vec<Value> = served(&mut fresh)?
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .collect();
        shutdown_exit_and_wait(&mut fresh)?;

        if fresh_findings.is_empty() {
            return Err(format!(
                "fixture: {example} must report a finding once `>=` becomes `>` in {relative}"
            ));
        }
        // The watched-file refresh defers the seam inventory by design, so
        // the comparison is over the findings of the change. A run that is
        // not full also lowers a warning to information by policy, so
        // severity is outside the comparison.
        let without_severity = |findings: &[Value]| -> Vec<Value> {
            findings
                .iter()
                .cloned()
                .map(|mut finding| {
                    if let Some(members) = finding.as_object_mut() {
                        members.remove("severity");
                    }
                    finding
                })
                .collect()
        };
        if without_severity(&after_event) != without_severity(&fresh_findings) {
            return Err(format!(
                "{example}: after the watched-file event the session serves {} findings, a fresh session serves {}: {after_event:?} against {fresh_findings:?}",
                after_event.len(),
                fresh_findings.len()
            ));
        }
        shutdown_exit_and_wait(&mut session)?;
    }
    Ok(())
}

/// A test file created outside the editor (an agent or a terminal writes the
/// missing boundary test) has no document sync. The creation event alone must
/// refresh, so the session stops reporting the gap the new test closes and
/// serves what a fresh session serves. Before this, the source watcher did not
/// ask for creations and the old "Missing check" stayed until another save.
#[test]
fn external_creation_of_a_discriminating_test_refreshes() -> Result<(), String> {
    // Findings without severity: a watched-file refresh is not full and lowers
    // a warning to information by policy (see the rewrite case above).
    fn findings(served: Vec<(String, Vec<Value>)>) -> Vec<Value> {
        served
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .map(|mut finding| {
                if let Some(members) = finding.as_object_mut() {
                    members.remove("severity");
                }
                finding
            })
            .collect()
    }
    let mut workspace = example_workspace("rust-discount-threshold")?;
    let root = workspace.root();
    let relative = "src/lib.rs";
    let original = workspace.read(relative)?;
    if !original.contains(">=") {
        return Err(format!("fixture: {relative} has no `>=` to move"));
    }
    workspace.write(relative, &original.replacen(">=", ">", 1))?;

    let cache = workspace.fresh_cache()?;
    let mut session = start_session(&root, &cache)?;
    let gap = full_refresh(&mut session)?;
    let with_gap = findings(served(&mut session)?);
    if with_gap.is_empty() {
        return Err("fixture: moving `>=` to `>` must report a boundary finding".to_string());
    }

    let created = "tests/at_threshold.rs";
    workspace.write(
        created,
        "use discount_threshold::discounted_total;\n\n#[test]\nfn exactly_at_threshold_pins_the_boundary() {\n    assert_eq!(discounted_total(10_000), 10_000);\n}\n",
    )?;
    let before = status_text(&gap, "/analysis_status/attempt_id").to_string();
    // No refresh request follows: the creation event alone must schedule one.
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(json!({"changes": [{"uri": workspace.uri(created)?, "type": 1}]})),
    )?;
    await_refresh(&mut session, &before, "watched_input")
        .map_err(|err| format!("creating {created} scheduled no refresh: {err}"))?;
    let after_event = findings(served(&mut session)?);

    let fresh_cache = workspace.fresh_cache()?;
    let mut fresh = start_session(&root, &fresh_cache)?;
    full_refresh(&mut fresh)?;
    let fresh_findings = findings(served(&mut fresh)?);
    shutdown_exit_and_wait(&mut fresh)?;

    // The new test must change what a fresh session says (the boundary is
    // now pinned), or this case proves nothing about staleness.
    if fresh_findings == with_gap {
        return Err(format!(
            "fixture: the boundary test must change the fresh findings, both serve {with_gap:?}"
        ));
    }
    if after_event != fresh_findings {
        return Err(format!(
            "after the creation event the session serves {after_event:?}, a fresh session serves {fresh_findings:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    Ok(())
}

/// Pytest's `testpaths` decides which tests are collected, so editing it in
/// `pyproject.toml` moves a Python finding with no source change. The change
/// event alone must refresh, and the session then serves what a fresh
/// session serves. Before this, the edit only reloaded ripr's own
/// configuration, which had not changed, and the old finding stayed.
#[cfg(feature = "lang-python")]
#[test]
fn external_pytest_config_edit_refreshes() -> Result<(), String> {
    fn findings(served: Vec<(String, Vec<Value>)>) -> Vec<Value> {
        served
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .map(|mut finding| {
                if let Some(members) = finding.as_object_mut() {
                    members.remove("severity");
                }
                finding
            })
            .collect()
    }
    // A Python preview finding is advisory, so the run status is `limited`,
    // not `full`: the explicit refresh is checked for its reason only.
    fn explicit_refresh(session: &mut LspSession) -> Result<Value, String> {
        let response = session.request_with_timeout(
            "workspace/executeCommand",
            json!({"command": "ripr.refresh", "arguments": []}),
            ANALYSIS_TIMEOUT,
        )?;
        expect_result(&response, "ripr.refresh")?;
        let status = status(session)?;
        if status_text(&status, "/analysis_status/reason") != "explicit_refresh"
            || status_text(&status, "/analysis_status/state") != "succeeded"
        {
            return Err(format!(
                "fixture: the explicit refresh must commit a snapshot, status: {status}"
            ));
        }
        Ok(status)
    }
    let mut workspace = example_workspace("python-bulk-discount")?;
    let root = workspace.root();
    let relative = "pricing/core.py";
    let original = workspace.read(relative)?;
    if !original.contains(">=") {
        return Err(format!("fixture: {relative} has no `>=` to move"));
    }
    workspace.write(relative, &original.replacen(">=", ">", 1))?;
    let config = "pyproject.toml";
    let pyproject = workspace.read(config)?;
    if !pyproject.contains("testpaths = [\"tests\"]") {
        return Err(format!(
            "fixture: {config} must collect `tests`: {pyproject}"
        ));
    }

    let cache = workspace.fresh_cache()?;
    let mut session = start_session(&root, &cache)?;
    let collected = explicit_refresh(&mut session)?;
    let while_collected = findings(served(&mut session)?);
    if while_collected.is_empty() {
        return Err("fixture: moving `>=` to `>` must report a Python finding".to_string());
    }

    workspace.write(
        config,
        &pyproject.replacen("testpaths = [\"tests\"]", "testpaths = [\"nothing\"]", 1),
    )?;
    let before = status_text(&collected, "/analysis_status/attempt_id").to_string();
    // No refresh request follows: the change event alone must schedule one.
    notify_changed(&mut session, &[workspace.uri(config)?])?;
    await_refresh(&mut session, &before, "watched_input")
        .map_err(|err| format!("editing {config} scheduled no refresh: {err}"))?;
    let after_event = findings(served(&mut session)?);

    let fresh_cache = workspace.fresh_cache()?;
    let mut fresh = start_session(&root, &fresh_cache)?;
    explicit_refresh(&mut fresh)?;
    let fresh_findings = findings(served(&mut fresh)?);
    shutdown_exit_and_wait(&mut fresh)?;

    if fresh_findings == while_collected {
        return Err(format!(
            "fixture: dropping the test directory from testpaths must change the fresh findings, both serve {while_collected:?}"
        ));
    }
    if after_event != fresh_findings {
        return Err(format!(
            "after the {config} event the session serves {after_event:?}, a fresh session serves {fresh_findings:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    Ok(())
}

/// A TypeScript source in a build-output directory that the repository
/// declares handwritten is analyzed, so an external rewrite of it refreshes
/// like any other source and the session serves what a fresh session serves.
#[test]
fn external_rewrite_of_a_declared_handwritten_source_refreshes() -> Result<(), String> {
    let example = "typescript-discount-threshold";
    let relative = "dist/pricing.ts";
    let mut workspace = example_workspace(example)?;
    // Move the source under `dist/`, which the adapter excludes by default,
    // and declare it handwritten.
    let source = workspace.read("src/pricing.ts")?;
    std::fs::remove_file(workspace.root().join("src/pricing.ts"))
        .map_err(|err| format!("remove src/pricing.ts failed: {err}"))?;
    workspace.write(relative, &source)?;
    let test = workspace.read("test/pricing.test.ts")?;
    if !test.contains("../src/pricing") {
        return Err(format!(
            "fixture: the example test no longer imports ../src/pricing: {test}"
        ));
    }
    workspace.write(
        "test/pricing.test.ts",
        &test.replace("../src/pricing", "../dist/pricing"),
    )?;
    workspace.write(
        "ripr.toml",
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n\n[languages.typescript]\nhandwritten_files = [\"dist/pricing.ts\"]\n",
    )?;
    workspace.commit_base()?;

    let root = workspace.root();
    let cache = workspace.fresh_cache()?;
    let mut session = start_session(&root, &cache)?;
    let clean = full_refresh(&mut session)?;
    if count(&served(&mut session)?, is_finding) != 0 {
        return Err("fixture: the committed workspace must start without findings".to_string());
    }
    if !source.contains(">=") {
        return Err(format!("fixture: {relative} has no `>=` to move"));
    }
    workspace.write(relative, &source.replacen(">=", ">", 1))?;
    let before = status_text(&clean, "/analysis_status/attempt_id").to_string();
    notify_changed(&mut session, &[workspace.uri(relative)?])?;
    await_refresh(&mut session, &before, "watched_input").map_err(|err| {
        format!(
            "an external rewrite of declared-handwritten {relative} scheduled no refresh: {err}"
        )
    })?;
    let findings = |session: &mut LspSession| -> Result<Vec<Value>, String> {
        Ok(served(session)?
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .map(|mut finding| {
                // A run that is not full lowers a warning to information.
                if let Some(members) = finding.as_object_mut() {
                    members.remove("severity");
                }
                finding
            })
            .collect())
    };
    let after_event = findings(&mut session)?;

    let fresh_cache = workspace.fresh_cache()?;
    let mut fresh = start_session(&root, &fresh_cache)?;
    full_refresh(&mut fresh)?;
    let fresh_findings = findings(&mut fresh)?;
    shutdown_exit_and_wait(&mut fresh)?;
    if fresh_findings.is_empty() {
        return Err(format!(
            "fixture: a fresh session must report a finding in declared-handwritten {relative}"
        ));
    }
    if after_event != fresh_findings {
        return Err(format!(
            "after the watched-file event the session serves {after_event:?}, a fresh session serves {fresh_findings:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

/// #18077: a commit on the current branch rewrites `refs/heads/<branch>`, not
/// `.git/HEAD`, and touches no source file. With base `HEAD` the analyzed
/// diff is now empty, so the loose-ref event alone must refresh and the
/// session must serve what a fresh session serves. Before this, only the root
/// `.git/HEAD` was watched and the old finding stayed on screen.
#[test]
fn a_commit_on_the_current_branch_refreshes_through_the_ref_watch() -> Result<(), String> {
    a_git_write_alone_refreshes(&["commit", "-q", "-am", "wip"], "refs/heads/main")
}

/// #20490: which files the diff covers follows the Git index. Untracking the
/// changed file writes only `.git/index`, and the index event alone must drop
/// the finding, as staging a new file must be able to bring one in.
#[test]
fn untracking_a_changed_file_refreshes_through_the_index_watch() -> Result<(), String> {
    a_git_write_alone_refreshes(&["rm", "-q", "--cached", "src/lib.rs"], "index")
}

/// Runs `git` on a workspace whose session shows a finding, delivers only the
/// watched-file event for `written` (below `.git`), and requires the session
/// to refresh to what a fresh session serves.
fn a_git_write_alone_refreshes(git: &[&str], written: &str) -> Result<(), String> {
    fn findings(served: Vec<(String, Vec<Value>)>) -> Vec<Value> {
        served
            .into_iter()
            .flat_map(|(_, diagnostics)| diagnostics)
            .filter(is_finding)
            .collect()
    }
    let mut workspace = example_workspace("rust-discount-threshold")?;
    let root = workspace.root();
    let relative = "src/lib.rs";
    let original = workspace.read(relative)?;
    if !original.contains(">=") {
        return Err(format!("fixture: {relative} has no `>=` to move"));
    }
    workspace.write(relative, &original.replacen(">=", ">", 1))?;

    // An editor that registers watchers: the ref watch exists only once the
    // client accepts its registration.
    let cache = workspace.fresh_cache()?;
    let mut session = LspSession::spawn_with_env(&[("RIPR_CACHE_DIR", &cache)])?;
    session.answer_server_requests = true;
    let initialize = session.request(
        "initialize",
        json!({
            "processId": null,
            "rootUri": editor_file_uri(&root)?,
            "initializationOptions": {
                "baseRef": "HEAD",
                "checkMode": "draft",
                "diagnosticProfile": "full"
            },
            "capabilities": {
                "textDocument": { "diagnostic": {} },
                "workspace": { "didChangeWatchedFiles": {
                    "dynamicRegistration": true, "relativePatternSupport": true
                } }
            },
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(json!({})))?;
    let gap = full_refresh(&mut session)?;
    let with_gap = findings(served(&mut session)?);
    if with_gap.is_empty() {
        return Err("fixture: moving `>=` to `>` must report a boundary finding".to_string());
    }

    run_compat_git(&root, git)?;
    let written = root.join(".git").join(written);
    if !written.is_file() {
        return Err(format!(
            "fixture: git {git:?} must write {}",
            written.display()
        ));
    }
    // The editor reports a change below the folder the server registered, which
    // is the canonical one, not a Windows short name like `RUNNER~1`.
    let written = std::fs::canonicalize(&written).map_err(|err| err.to_string())?;
    let written = PathBuf::from(written.to_string_lossy().trim_start_matches(r"\\?\"));
    let before = status_text(&gap, "/analysis_status/attempt_id").to_string();
    // No refresh request follows: the event alone must schedule one.
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(json!({"changes": [{"uri": editor_file_uri(&written)?, "type": 2}]})),
    )?;
    await_refresh(&mut session, &before, "watched_input")
        .map_err(|err| format!("git {git:?} scheduled no refresh: {err}"))?;
    let after_event = findings(served(&mut session)?);

    let fresh_cache = workspace.fresh_cache()?;
    let mut fresh = start_session(&root, &fresh_cache)?;
    let fresh_response = fresh.request_with_timeout(
        "workspace/executeCommand",
        json!({"command": "ripr.refresh", "arguments": []}),
        ANALYSIS_TIMEOUT,
    )?;
    expect_result(&fresh_response, "ripr.refresh")?;
    let fresh_findings = findings(served(&mut fresh)?);
    shutdown_exit_and_wait(&mut fresh)?;

    // Git must change what a fresh session says (nothing left to analyze
    // against `HEAD`), or this case proves nothing about staleness.
    if fresh_findings == with_gap {
        return Err(format!(
            "fixture: git {git:?} must change the fresh findings, both serve {with_gap:?}"
        ));
    }
    if after_event != fresh_findings {
        return Err(format!(
            "after git {git:?} the session serves {after_event:?}, a fresh session serves {fresh_findings:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    Ok(())
}

const DOCTEST_CONFIG: &str = "[tool.pytest.ini_options]\naddopts = \"--doctest-glob=docs/*.rst\"\n";
const DOCTEST_GUIDE: &str = "docs/guide.rst";
const DOCTEST_PROMPT: &str = ">>> from pkg.core import double\n>>> double(5)\n10\n";

fn changed_python_doctest_workspace(label: &str) -> Result<Workspace, String> {
    let workspace = Workspace {
        owned: unique_compat_fixture_root(label)?,
        next_cache: 0,
    };
    workspace.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    workspace.write("pyproject.toml", DOCTEST_CONFIG)?;
    workspace.write("pkg/__init__.py", "")?;
    workspace.write("pkg/core.py", "def double(value):\n    return value * 2\n")?;
    workspace.commit_base()?;
    workspace.write("pkg/core.py", "def double(value):\n    return value * 3\n")?;
    Ok(workspace)
}

fn doctest_owner_finding(workspace: &Workspace, session: &mut LspSession) -> Result<Value, String> {
    let owner_uri = workspace.uri("pkg/core.py")?;
    let rows: Vec<_> = served(session)?
        .into_iter()
        .filter(|(uri, _)| super::same_fixture_file_uri(uri, &owner_uri))
        .flat_map(|(_, diagnostics)| diagnostics)
        .filter(is_finding)
        .collect();
    let [mut finding]: [Value; 1] = rows
        .try_into()
        .map_err(|rows: Vec<Value>| format!("expected one Python owner finding: {rows:?}"))?;
    // Interactive refreshes can lower the warning severity.
    if let Some(members) = finding.as_object_mut() {
        members.remove("severity");
    }
    Ok(finding)
}

/// A fresh server reads the saved workspace with its own empty cache.
fn check_doctest_owner(
    workspace: &mut Workspace,
    live: &mut LspSession,
    event: &str,
    active: bool,
) -> Result<(), String> {
    let finding = doctest_owner_finding(workspace, live)?;
    let mut fresh = start_session(&workspace.root(), &workspace.fresh_cache()?)?;
    explicit_refresh(&mut fresh)?;
    let oracle = doctest_owner_finding(workspace, &mut fresh)?;
    shutdown_exit_and_wait(&mut fresh)?;
    let guide_uri = workspace.uri(DOCTEST_GUIDE)?;
    let expected = if active {
        "static_unknown"
    } else {
        "no_static_path"
    };
    let has_prompt = finding["relatedInformation"]
        .as_array()
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                super::same_fixture_file_uri(status_text(row, "/location/uri"), &guide_uri)
                    && row
                        .pointer("/location/range/start/line")
                        .and_then(Value::as_u64)
                        == Some(1)
            })
        });
    if finding != oracle
        || status_text(&finding, "/data/classification") != expected
        || has_prompt != active
    {
        return Err(format!(
            "{event}: expected {expected} on the owner with prompt link = {active}; live: {finding}; fresh: {oracle}"
        ));
    }
    Ok(())
}

fn notify_file_event(live: &mut LspSession, uri: &str, kind: u8) -> Result<(), String> {
    live.notify(
        "workspace/didChangeWatchedFiles",
        Some(json!({"changes": [{"uri": uri, "type": kind}]})),
    )
}

/// Changing only a collected doctest must change the diagnostic on the
/// Python owner. Each event is the sole refresh trigger for the live session.
#[test]
fn collected_python_doctest_changes_refresh_the_owner_diagnostic() -> Result<(), String> {
    let mut workspace = changed_python_doctest_workspace("differential-python-doctest")?;
    let root = workspace.root();
    let uri = workspace.uri(DOCTEST_GUIDE)?;
    let mut live = start_session(&root, &workspace.fresh_cache()?)?;
    let mut status = explicit_refresh(&mut live)?;
    for (event, text, file_change) in [
        ("create", Some(DOCTEST_PROMPT), Some(1)),
        ("edit", Some("Ordinary prose\n"), Some(2)),
        ("restore", Some(DOCTEST_PROMPT), Some(2)),
        ("delete", None, Some(3)),
        ("open", Some(DOCTEST_PROMPT), None),
    ] {
        if let Some(text) = text {
            workspace.write(DOCTEST_GUIDE, text)?;
        } else {
            std::fs::remove_file(root.join(DOCTEST_GUIDE))
                .map_err(|err| format!("remove guide: {err}"))?;
        }
        let before = status_text(&status, "/analysis_status/attempt_id").to_owned();
        let reason = if let Some(kind) = file_change {
            notify_file_event(&mut live, &uri, kind)?;
            "watched_input"
        } else {
            live.notify(
                "textDocument/didOpen",
                Some(json!({"textDocument": {
                    "uri": uri, "languageId": "restructuredtext", "version": 1, "text": DOCTEST_PROMPT
                }})),
            )?;
            "did_open"
        };
        status = await_refresh(&mut live, &before, reason)
            .map_err(|err| format!("{event} did not refresh the doctest owner: {err}"))?;
        check_doctest_owner(
            &mut workspace,
            &mut live,
            event,
            text == Some(DOCTEST_PROMPT),
        )?;
    }
    shutdown_exit_and_wait(&mut live)
}

#[test]
fn python_doctest_configuration_and_conftest_changes_refresh_the_owner() -> Result<(), String> {
    const CONFIG: &str = "pyproject.toml";
    const DISABLED: &str = "[tool.pytest.ini_options]\n";
    const CONFTEST: &str = "docs/conftest.py";
    let mut workspace = changed_python_doctest_workspace("differential-doctest-config")?;
    workspace.write(DOCTEST_GUIDE, DOCTEST_PROMPT)?;
    let root = workspace.root();
    let config_uri = workspace.uri(CONFIG)?;
    let conftest_uri = workspace.uri(CONFTEST)?;
    let mut live = start_session(&root, &workspace.fresh_cache()?)?;
    let baseline = explicit_refresh(&mut live)?;
    check_doctest_owner(&mut workspace, &mut live, "initial collection", true)?;

    workspace.write(CONFIG, DISABLED)?;
    notify_file_event(&mut live, &config_uri, 2)?;
    await_refresh(
        &mut live,
        status_text(&baseline, "/analysis_status/attempt_id"),
        "watched_input",
    )?;
    check_doctest_owner(
        &mut workspace,
        &mut live,
        "external pytest config edit",
        false,
    )?;

    live.notify(
        "textDocument/didOpen",
        Some(json!({"textDocument": {
            "uri": config_uri, "languageId": "toml", "version": 1, "text": DISABLED
        }})),
    )?;
    // Establish a settled snapshot before the ordinary editor change/save.
    let before_save = explicit_refresh(&mut live)?;
    live.notify("textDocument/didChange", Some(json!({
        "textDocument": {"uri": config_uri, "version": 2}, "contentChanges": [{"text": DOCTEST_CONFIG}]
    })))?;
    workspace.write(CONFIG, DOCTEST_CONFIG)?;
    live.notify(
        "textDocument/didSave",
        Some(json!({
            "textDocument": {"uri": config_uri}, "text": DOCTEST_CONFIG
        })),
    )?;
    let mut status = await_refresh(
        &mut live,
        status_text(&before_save, "/analysis_status/attempt_id"),
        "did_save",
    )?;
    check_doctest_owner(&mut workspace, &mut live, "editor pytest config save", true)?;

    for (event, kind, active) in [("create conftest", 1, false), ("delete conftest", 3, true)] {
        if active {
            std::fs::remove_file(root.join(CONFTEST))
                .map_err(|err| format!("remove conftest: {err}"))?;
        } else {
            workspace.write(CONFTEST, "collect_ignore = [\"guide.rst\"]\n")?;
        }
        notify_file_event(&mut live, &conftest_uri, kind)?;
        status = await_refresh(
            &mut live,
            status_text(&status, "/analysis_status/attempt_id"),
            "watched_input",
        )?;
        check_doctest_owner(&mut workspace, &mut live, event, active)?;
    }
    shutdown_exit_and_wait(&mut live)
}

/// #13754. A fresh and a long-lived server must agree even when a
/// same-length macro edit changes the value sent to the changed predicate.
#[test]
fn warm_saves_follow_the_generated_boundary_test() -> Result<(), String> {
    const EDGE: &str = "tests/edge.rs";
    const LIB: &str = "src/lib.rs";
    const NEAR: &str = r"use read_gate::gate;

macro_rules! case {
    ($name:ident, $item:expr) => {
        #[test]
        fn $name() {
            assert_eq!(gate($item), 1);
        }
    };
}

case!(boundary, 11);
";
    let forward = NEAR.replace("boundary, 11", "boundary, 10");
    let ignore = forward.replace("gate($item)", "gate(11u32)");
    let gate = |pulse| {
        format!(
            "pub fn gate(input: u32) -> u32 {{\n    if input >= 10 {{ 1 }} else {{ 0 }}\n}}\n// pulse {pulse}\n"
        )
    };
    let mut ws = Workspace {
        owned: unique_compat_fixture_root("warm-case")?,
        next_cache: 0,
    };
    ws.write(
        "Cargo.toml",
        "[package]\nname = \"read_gate\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    ws.write(LIB, &gate(0).replace(">= 10", "> 10"))?;
    ws.write(EDGE, NEAR)?;
    ws.commit_base()?;
    ws.write(LIB, &gate(0))?;
    let owner = ws.uri(LIB)?;
    let edge = ws.uri(EDGE)?;
    let open = |s: &mut LspSession, uri: &str, text: &str, version: usize| {
        s.notify(
            "textDocument/didOpen",
            Some(json!({"textDocument": {
                "uri": uri, "languageId": "rust", "version": version, "text": text
            }})),
        )
    };
    // Keep the entire document, including every diagnostic field. Only
    // the per-snapshot resultId may differ between distinct sessions.
    let pull = |s: &mut LspSession| -> Result<Value, String> {
        let method = "workspace/diagnostic";
        let response =
            s.request_with_timeout(method, json!({"previousResultIds": []}), ANALYSIS_TIMEOUT)?;
        let result = expect_result(&response, method)?;
        assert_eq!(result["items"].as_array().map(Vec::len), Some(1));
        let mut doc = result["items"][0].clone();
        assert!(doc["resultId"].is_string());
        doc.as_object_mut()
            .ok_or("expected document")?
            .remove("resultId");
        Ok(doc)
    };
    let live_cache = ws.fresh_cache()?;
    let mut live = start_session(&ws.root(), &live_cache)?;
    open(&mut live, &owner, &gate(0), 1)?;
    let mut current = await_refresh(&mut live, "", "did_open")?;
    let mut previous = 0;
    let mut prior_text = NEAR;
    // Edit only the comment between test edits to force a real refresh
    // with identical test bytes. A repeated save alone is deduplicated.
    let cases = [
        (NEAR, 0, "weakly_exposed"),
        (NEAR, 1, "weakly_exposed"),
        (&forward, 1, "exposed"),
        (&forward, 2, "exposed"),
        (&ignore, 2, "weakly_exposed"),
        (&ignore, 3, "weakly_exposed"),
        (&forward, 3, "exposed"),
        (&forward, 4, "exposed"),
    ];
    for (i, (text, pulse, expected)) in cases.into_iter().enumerate() {
        let step = i + 1;
        let source = gate(pulse);
        if step > 1 {
            if step == 2 {
                open(&mut live, &edge, NEAR, 1)?;
                assert_eq!(refresh_generation(&status(&mut live)?)?, previous);
            }
            let (path, uri, saved, version) = if prior_text == text {
                (LIB, &owner, source.as_str(), pulse + 1)
            } else {
                (EDGE, &edge, text, step)
            };
            assert_ne!(ws.read(path)?, saved);
            live.notify("textDocument/didChange", Some(json!({
                "textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": saved}]
            })))?;
            // A buffer already matching disk can register an external save.
            // Observe the dirty buffer before updating persisted bytes.
            let dirty = status(&mut live)?;
            assert_eq!(refresh_generation(&dirty)?, previous);
            assert_eq!(dirty["analysis_status"]["pending"], false);
            ws.write(path, saved)?;
            live.notify(
                "textDocument/didSave",
                Some(json!({"textDocument": {"uri": uri}})),
            )?;
            current = await_refresh(
                &mut live,
                status_text(&current, "/analysis_status/attempt_id"),
                "did_save",
            )?;
        }
        prior_text = text;
        assert_eq!(ws.read(EDGE)?, text);
        assert_eq!(ws.read(LIB)?, source);
        assert_eq!(text.len(), NEAR.len());
        let generation = refresh_generation(&current)?;
        assert!(generation > previous);
        previous = generation;
        assert_eq!(current["run_status"], "seams_deferred");
        let report = pull(&mut live)?;
        assert_eq!(report["kind"], "full");
        assert!(super::same_fixture_file_uri(
            report["uri"].as_str().unwrap_or(""),
            &owner
        ));
        assert_eq!(report["items"].as_array().map(Vec::len), Some(1));
        let d = &report["items"][0];
        let data = &d["data"];
        assert!(is_finding(d));
        assert_eq!(
            data["primary_anchor"],
            json!({"file":"src/lib.rs","line":2,"owner":"gate"})
        );
        assert_eq!(
            data["diagnostic_id"],
            "gap:rust:src/lib.rs:gate:predicate_boundary:predicate:input==10"
        );
        assert_eq!(
            d["range"],
            json!({"start":{"line":1,"character":7},"end":{"line":1,"character":18}})
        );
        assert_eq!(data["related_tests_total"], 1);
        assert_eq!(data["related_tests"].as_array().map(Vec::len), Some(1));
        let test = &data["related_tests"][0];
        assert_eq!(test["file"], EDGE);
        assert_eq!(test["name"], "boundary");
        assert_eq!(test["line"], 12);
        assert_eq!(test["oracle_kind"], "exact_value");
        assert_eq!(d["code"], expected, "step {step}");
        assert_eq!(data["classification"], expected, "step {step}");
        assert_eq!(d["severity"], if expected == "exposed" { 3 } else { 2 });
        let mut fresh = start_session(&ws.root(), &ws.fresh_cache()?)?;
        open(&mut fresh, &owner, &source, pulse + 1)?;
        let fresh_status = await_refresh(&mut fresh, "", "did_open")?;
        let comparison = pull(&mut fresh)?;
        shutdown_exit_and_wait(&mut fresh)?;
        assert_eq!(fresh_status["run_status"], "seams_deferred");
        assert_eq!(report, comparison, "step {step}");
    }
    shutdown_exit_and_wait(&mut live)
}
