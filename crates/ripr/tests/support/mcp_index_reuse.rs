//! A worktree refresh admits the changed package for its check, then indexes
//! every package for the seam inventory. Only the parse inputs can be shared.

use super::*;
use std::fmt::Write as _;
use std::fs;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const TIMEOUT: Duration = Duration::from_mins(3);
const BASE: &str = "pub fn is_adult(age: i32) -> bool {
    age > 18
}
#[cfg(test)]
mod tests {
    use super::is_adult;
    #[test]
    fn adult() { assert!(is_adult(30)); }
}
";

fn start(root: &Path, cache: &Path) -> TestResult<SequentialStdio> {
    fs::create_dir(cache)?;
    let mut session = SequentialStdio::spawn_with_env(
        root,
        &[
            (
                "RIPR_CACHE_DIR",
                cache.to_str().ok_or("non-UTF-8 cache path")?,
            ),
            ("RIPR_REPO_EXPOSURE_LATENCY_TRACE", "1"),
            ("RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN", ""),
            ("RAYON_NUM_THREADS", "1"),
        ],
    )?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    Ok(session)
}

fn refresh(session: &mut SequentialStdio, id: &str) -> TestResult<(Value, Value)> {
    let data = read_refresh(session, id)?;
    assert_eq!(data.0["scope"]["consumed_source_commitment"], "established");
    Ok(data)
}

fn read_refresh(session: &mut SequentialStdio, id: &str) -> TestResult<(Value, Value)> {
    let reply = session.call_tool(
        id,
        "ripr_refresh",
        json!({"source":"worktree","base":"HEAD~1"}),
        TIMEOUT,
    )?;
    let mut result = structured_tool_success(&reply, id)?;
    assert_eq!(result["attempt"]["state"], "completed");
    assert_eq!(result["fresh_for_working_tree"], true);
    // A cold session has no previous snapshot to report changes from.
    result
        .as_object_mut()
        .ok_or("refresh object")?
        .remove("since_previous");
    let reply = session.call_tool(&format!("{id}-gaps"), "ripr_list_gaps", json!({}), TIMEOUT)?;
    let gaps = structured_tool_success(&reply, "list gaps")?;
    assert_eq!(gaps["snapshot_id"], result["snapshot"]["snapshot_id"]);
    Ok((result, gaps))
}

fn trace(mut session: SequentialStdio) -> TestResult<String> {
    session.stdin = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while session.child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            return Err("MCP server did not exit on EOF".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(session.child.wait()?.success());
    let bytes = session
        .stderr
        .take()
        .ok_or("missing trace reader")?
        .join()
        .map_err(|_join_error| "trace reader panicked")?;
    Ok(String::from_utf8(bytes)?)
}

#[test]
fn edited_refresh_reuses_unchanged_inventory_inputs_and_matches_cold() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("repo");
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("peer/src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='example'\nversion='0.1.0'\nedition='2024'\n[workspace]\nmembers=['peer']\n",
    )?;
    fs::write(
        root.join("peer/Cargo.toml"),
        "[package]\nname='peer'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    // Eight distinct texts exceed the four short parses held per worker.
    // The same text at different paths may share syntax, never file facts.
    // Padding takes each text over the shared store's 1 KiB threshold.
    let padding = "// filler line\n".repeat(80);
    let mut modules = String::new();
    for file in 0..96 {
        writeln!(modules, "mod peer{file};")?;
        let i = file % 8;
        let text = format!(
            "pub fn check_{i}(v: i32) -> bool {{ v >= {i} }}\n\
             #[cfg(test)] mod tests {{ use super::check_{i} as check; \
             #[test] fn boundary() {{ assert!(check({i})); }} }}\n{padding}"
        );
        fs::write(root.join(format!("peer/src/peer{file}.rs")), text)?;
    }
    modules.push_str("pub fn peer(v: i32) -> bool { v >= 42 }\n");
    fs::write(root.join("peer/src/lib.rs"), modules)?;
    fs::write(root.join("src/lib.rs"), "pub mod pricing;\n")?;
    let source = root.join("src/pricing.rs");
    fs::write(&source, BASE)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "base")?;
    fs::write(&source, BASE.replace("> 18", ">= 18"))?;
    commit_fixture(&root, "widen boundary")?;

    let cache = scratch.path().join("cache");
    let mut session = start(&root, &cache)?;
    let first = refresh(&mut session, "first")?;
    assert_eq!(first, refresh(&mut session, "repeat")?);
    // Moving the disk cache rules out a warm disk hit for the peer. The
    // changed package is still read by the diff before the full inventory.
    fs::rename(&cache, scratch.path().join("old-cache"))?;
    fs::create_dir(&cache)?;
    let changed = BASE.replace("> 18", ">= 16");
    fs::write(&source, &changed)?;
    let edited = refresh(&mut session, "edited")?;
    assert_ne!(first.1["snapshot_id"], edited.1["snapshot_id"]);
    assert_ne!(first.1["items"], edited.1["items"]);
    assert!(
        edited.1["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| {
                item["canonical_id"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(":age==16"))
            }))
    );
    let phases = trace(session)?;
    // Count actual parses, including derived index passes on disk hits.
    let mut receipts = phases
        .lines()
        .filter_map(|line| line.strip_prefix("ripr_work_counts "));
    let counts: Value = serde_json::from_str(receipts.next().ok_or("no work counts")?)?;
    assert!(receipts.next().is_none());
    let parses = counts["rust_file_parses"]
        .as_u64()
        .ok_or("no file parse count")?;
    eprintln!("MCP Rust file parses across cold, repeat and edit: {parses}");

    let mut cold = start(&root, &scratch.path().join("cold-cache"))?;
    assert_eq!(edited, refresh(&mut cold, "cold")?);
    // Dropping one of two leading BOMs leaves bytes equal to the previous
    // reading. A fresh read drops the remaining BOM. Same findings as LF,
    // but the commitment still identifies the raw bytes.
    fs::write(&source, format!("\u{feff}\u{feff}{changed}"))?;
    let double = refresh(&mut cold, "two-marks")?;
    fs::write(&source, format!("\u{feff}{changed}"))?;
    let single = refresh(&mut cold, "one-mark")?;
    assert_ne!(double.1["items"], single.1["items"]);
    assert_eq!(edited.1["items"], single.1["items"]);
    assert_ne!(edited.1["snapshot_id"], single.1["snapshot_id"]);

    // Change only the declaring module. The child still has identical
    // bytes and parse facts, but its production gaps must disappear.
    let owner = root.join("src/lib.rs");
    fs::write(&owner, "#[cfg(test)]\npub mod pricing;\n")?;
    let gated = read_refresh(&mut cold, "test-only")?;
    assert_eq!(
        gated.0["snapshot"]["outcome_kind"],
        "no_behavioral_candidates"
    );
    assert_eq!(gated.0["scope"]["repair_cards"], "withheld");
    assert_eq!(gated.1["items"], json!([]));
    fs::write(&owner, "pub mod pricing;\n")?;
    assert_eq!(single, refresh(&mut cold, "restored")?);

    let statuses: Vec<_> = phases
        .lines()
        .filter_map(|line| line.split_once("phase=file_fact_cache status="))
        .filter_map(|(_, rest)| rest.split_whitespace().next())
        .collect();
    assert!(phases.contains("phase=diff_scoped_inventory status=staged_result_reused"));
    assert_eq!(
        statuses,
        [
            "start_review_scope_files_99_production_99",
            "hits_2_misses_97_corrupt_0_store_errors_0",
            "start_review_scope_files_99_production_99",
            "hits_99_misses_0_corrupt_0_store_errors_0",
        ]
    );
    // At least the eight distinct peer texts need a cold parse. These
    // calls used 514 parses on main and 423 with only file facts shared.
    // A budget of 280 leaves room above the measured 175.
    assert!((8..=280).contains(&parses), "{counts}");
    Ok(())
}

const MEMO_PRICING: &str = "pub fn is_adult(age: i32) -> bool {
    age > 18
}
pub fn free_shipping(total: i32) -> bool {
    total > 100
}
pub fn is_long(len: usize) -> bool {
    len > 5
}
pub fn is_minor(age: i32) -> bool {
    age < 13
}
";
const MEMO_RENAMED: &str = "use crate::pricing::is_adult as check;
#[test]
fn boundary() {
    assert!(check(18));
}
";
const MEMO_ALIASED: &str = "#[crate::test]
fn ships_at_the_boundary() {
    assert!(crate::pricing::free_shipping(100));
}
";
const MEMO_GATED: &str = "#[cfg(feature = \"extra\")]
#[test]
fn long_at_the_boundary() {
    assert!(crate::pricing::is_long(5));
}
";
const MEMO_ROOT: &str = "use macros::wrapped as test;
pub mod pricing;
#[cfg(test)]
mod renamed;
#[cfg(test)]
mod aliased;
#[cfg(test)]
mod gated;
";
const MEMO_MANIFEST: &str = "[package]
name = 'example'
version = '0.1.0'
edition = '2024'
[dependencies]
macros = { path = 'macros' }
[features]
default = ['extra']
extra = []
[workspace]
members = ['macros']
";

/// The readings one server answered from memory, by memo family: the index
/// passes' exact-text memos, then the whole-file assertion readings.
fn kept_reading_hits(session: SequentialStdio) -> TestResult<[u64; 2]> {
    let phases = trace(session)?;
    let mut receipts = phases
        .lines()
        .filter_map(|line| line.strip_prefix("ripr_work_counts "));
    let counts: Value = serde_json::from_str(receipts.next().ok_or("no work counts")?)?;
    assert!(receipts.next().is_none());
    let read = |field: &str| {
        counts[field]
            .as_u64()
            .ok_or_else(|| format!("no `{field}` in {counts}"))
    };
    Ok([
        read("process_text_memo_hits")?,
        read("process_assertion_reading_hits")?,
    ])
}

/// What a server that never saw an earlier text answers for the worktree,
/// and the readings its one refresh answered from memory.
fn new_server_answer(
    root: &Path,
    scratch: &Path,
    step: &str,
) -> TestResult<((Value, Value), [u64; 2])> {
    let mut session = start(root, &scratch.join(format!("cache-{step}")))?;
    let answer = read_refresh(&mut session, step)?;
    Ok((answer, kept_reading_hits(session)?))
}

/// The gaps one refresh lists, in order: each canonical id and its class.
fn listed(answer: &(Value, Value)) -> Vec<String> {
    answer.1["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let text = |key: &str| item[key].as_str().unwrap_or("?").to_string();
            format!("{} {}", text("canonical_id"), text("class"))
        })
        .collect()
}

/// #21685: the server keeps, between refreshes, the per-file answers of the
/// index passes (the name scopes around a test that renames an import, a
/// file's `use .. as test`) and each test file's assertion reading. One
/// session walks an edit, its undo, an added, a deleted and a renamed test
/// file, a feature default and the crate root's test alias. After each step
/// it must answer what a server started on that worktree answers.
#[test]
fn a_long_session_answers_each_worktree_like_a_new_server() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("repo");
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("macros/src"))?;
    fs::write(root.join("Cargo.toml"), MEMO_MANIFEST)?;
    fs::write(
        root.join("macros/Cargo.toml"),
        "[package]\nname = 'macros'\nversion = '0.1.0'\nedition = '2024'\n[lib]\nproc-macro = true\n",
    )?;
    fs::write(
        root.join("macros/src/lib.rs"),
        "use proc_macro::TokenStream;\n#[proc_macro_attribute]\n\
         pub fn wrapped(_args: TokenStream, item: TokenStream) -> TokenStream {\n    item\n}\n\
         #[cfg(test)]\nmod tests {\n    #[test]\n    fn runs() {}\n}\n",
    )?;
    let file = |name: &str| root.join("src").join(name);
    fs::write(file("lib.rs"), MEMO_ROOT)?;
    fs::write(file("pricing.rs"), MEMO_PRICING)?;
    fs::write(file("renamed.rs"), MEMO_RENAMED)?;
    fs::write(file("aliased.rs"), MEMO_ALIASED)?;
    fs::write(file("gated.rs"), MEMO_GATED)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "base")?;
    fs::write(
        file("pricing.rs"),
        MEMO_PRICING
            .replace("> 18", ">= 18")
            .replace("> 100", ">= 100")
            .replace("> 5", ">= 5"),
    )?;
    // The check indexes the changed packages and their dependents, so the
    // macro package changes too: the root's alias is judged with it in view.
    let macros = fs::read_to_string(root.join("macros/src/lib.rs"))?;
    fs::write(
        root.join("macros/src/lib.rs"),
        macros.replace(
            "fn runs() {}",
            "fn runs() {\n        assert_eq!(1 + 1, 2);\n    }",
        ),
    )?;
    commit_fixture(&root, "widen three boundaries")?;

    let mut session = start(&root, &scratch.path().join("cache"))?;
    // What the one-refresh servers answered from memory, summed by family.
    let within_one_refresh = std::cell::Cell::new([0_u64; 2]);
    let step = |name: &str, session: &mut SequentialStdio| -> TestResult<Vec<String>> {
        let kept = read_refresh(session, name)?;
        let (fresh, hits) = new_server_answer(&root, scratch.path(), name)?;
        assert_eq!(kept, fresh, "step {name}");
        let [text, readings] = within_one_refresh.get();
        within_one_refresh.set([text + hits[0], readings + hits[1]]);
        let ids = listed(&kept);
        eprintln!("step {name}: {ids:?}");
        Ok(ids)
    };

    let base = step("base", &mut session)?;

    // The renamed import now names another function: same test, same lines.
    fs::write(
        file("renamed.rs"),
        MEMO_RENAMED.replace("is_adult as check", "is_minor as check"),
    )?;
    let retargeted = step("retargeted", &mut session)?;
    assert_ne!(base, retargeted);

    // The earlier text again: its kept answers are the ones to serve.
    fs::write(file("renamed.rs"), MEMO_RENAMED)?;
    assert_eq!(base, step("undone", &mut session)?);

    // The same text under another name, and the old file gone.
    fs::rename(file("renamed.rs"), file("moved.rs"))?;
    fs::write(
        file("lib.rs"),
        MEMO_ROOT.replace("mod renamed;", "mod moved;"),
    )?;
    step("renamed", &mut session)?;

    // A deleted test file, still declared.
    fs::remove_file(file("moved.rs"))?;
    let deleted = step("deleted", &mut session)?;
    assert_ne!(base, deleted);

    // A new file holding the retargeted text the session read before.
    fs::write(
        file("moved.rs"),
        MEMO_RENAMED.replace("is_adult as check", "is_minor as check"),
    )?;
    step("added", &mut session)?;
    fs::write(file("moved.rs"), MEMO_RENAMED)?;
    fs::rename(file("moved.rs"), file("renamed.rs"))?;
    fs::write(file("lib.rs"), MEMO_ROOT)?;
    assert_eq!(base, step("restored", &mut session)?);

    // The gated test file keeps its text; the package's defaults change.
    fs::write(
        root.join("Cargo.toml"),
        MEMO_MANIFEST.replace("default = ['extra']", "default = []"),
    )?;
    let ungated = step("feature-off", &mut session)?;
    assert_ne!(base, ungated);
    fs::write(root.join("Cargo.toml"), MEMO_MANIFEST)?;
    assert_eq!(base, step("feature-on", &mut session)?);

    // The crate root stops binding `test`; `aliased.rs` keeps its text.
    fs::write(
        file("lib.rs"),
        MEMO_ROOT.replace("use macros::wrapped as test;\n", ""),
    )?;
    let unaliased = step("alias-removed", &mut session)?;
    assert_ne!(base, unaliased);
    fs::write(file("lib.rs"), MEMO_ROOT)?;
    assert_eq!(base, step("alias-restored", &mut session)?);

    // The session did answer from what it kept between refreshes: in each
    // memo family it answered more readings from memory than all the
    // one-refresh servers together, which read the same worktrees. A server
    // that kept nothing passes every comparison above and fails here.
    let kept = kept_reading_hits(session)?;
    let alone = within_one_refresh.get();
    eprintln!("readings answered from memory: session {kept:?}, one-refresh servers {alone:?}");
    assert!(kept[0] > alone[0], "text memos: {kept:?} against {alone:?}");
    assert!(kept[1] > alone[1], "readings: {kept:?} against {alone:?}");
    Ok(())
}
