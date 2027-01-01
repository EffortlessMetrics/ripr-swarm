//! #18997: a source-review attestation carries across a base merge only when the
//! merge leaves the PR's own change identical: same patch lines, the same file
//! modes, and each hunk exactly where the base's own change moved it.
use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

use super::{expect_outcome, review, script};

const H0: &str = "1000000000000000000000000000000000000000";
const MB: &str = "2000000000000000000000000000000000000000";
const P1: &str = "3000000000000000000000000000000000000000";
const BASE: &str = "main";
const BEFORE: &str = "@@ -10,3 +10,4 @@ fn a()\n ctx one\n+added line\n ctx two\n ctx three";
const AFTER: &str = "@@ -14,3 +14,4 @@ fn moved()\n ctx one\n+added line\n ctx two\n ctx three";
/// The base's own change to src/a.rs: four lines above the PR hunk, so the
/// hunk moves from line 10 to line 14.
const MAIN: &str = "@@ -1,3 +1,7 @@\n a\n+m1\n+m2\n+m3\n+m4\n b\n c";
const FILE_MODE: &str = "100644";
const ADMIT: Option<&str> = None;
const SHAPE: Option<&str> = Some("is not a two-parent merge commit");
const OFF_BASE: Option<&str> = Some("is not an ancestor of the live base");
const DIFFERS: Option<&str> = Some("differs from the change at");
const TRUNCATED: Option<&str> = Some("truncated or has a file without a readable patch");
const UNREAD: Option<&str> = Some("could not be read");
const SPOKEN: Option<&str> = Some("has its own trusted review statement");
const MODE: Option<&str> = Some("different file mode");
const MOVED: Option<&str> = Some("is not where the base's change moved it");

fn sha(n: u32) -> String {
    format!("{n:040x}")
}

fn file(name: &str, patch: &str) -> Value {
    let additions = patch.lines().filter(|l| l.starts_with('+')).count();
    let deletions = patch.lines().filter(|l| l.starts_with('-')).count();
    json!({
        "filename": name,
        "status": "modified",
        "additions": additions,
        "deletions": deletions,
        "patch": patch,
    })
}

fn marker_at(head: &str) -> Value {
    review(
        "agent",
        "COMMENTED",
        head,
        "2026-12-10T10:00:00Z",
        "SOURCE_REVIEW_READY",
    )
}

fn statement_at(head: &str, body: &str) -> Value {
    review("other", "COMMENTED", head, "2026-12-10T12:00:00Z", body)
}

/// src/a.rs at `commit`: the given mode and a blob unique to the commit.
fn blob_at(facts: &mut Value, commit: &str, mode: &str) {
    facts["entries"][commit]["src/a.rs"] = json!([mode, format!("b{}", &commit[..39])]);
}

/// One merge hop: `merge` = merge(`earlier`, `merged`), repeating the change
/// after the base inserted four lines above it.
fn hop(facts: &mut Value, merge: &str, earlier: &str, merged: &str) {
    for commit in [MB, merged, earlier, merge] {
        blob_at(facts, commit, FILE_MODE);
    }
    facts["compare"][format!("{MB}...{merged}")] =
        json!({"merge_base_commit": {"sha": MB}, "files": [file("src/a.rs", MAIN)]});
    facts["parents"][merge] = json!([earlier, merged]);
    facts["compare"][format!("{merged}...{BASE}")] = json!({"status": "ahead"});
    facts["compare"][format!("{merged}...{merge}")] =
        json!({"merge_base_commit": {"sha": merged}, "files": [file("src/a.rs", AFTER)]});
    facts["compare"][format!("{merged}...{earlier}")] =
        json!({"merge_base_commit": {"sha": MB}, "files": [file("src/a.rs", BEFORE)]});
}

/// A chain of `hops` clean merges from the attested H0; returns the last head.
fn chain(hops: u32) -> (Value, String) {
    let mut facts = json!({"base": BASE, "parents": {}, "compare": {}, "entries": {}});
    let mut earlier = H0.to_owned();
    for i in 0..hops {
        let merge = sha(0x200 + i);
        let merged = if i == 0 {
            P1.to_owned()
        } else {
            sha(0x100 + i)
        };
        hop(&mut facts, &merge, &earlier, &merged);
        earlier = merge;
    }
    (facts, earlier)
}

fn run(reviews: &Value, facts: Option<&Value>, head: &str, tag: &str) -> Result<Output, String> {
    let path = std::env::temp_dir().join(format!(
        "review-disposition-carry-{}-{tag}.json",
        std::process::id()
    ));
    let mut command = Command::new("python3");
    command
        .arg("-I")
        .arg(script()?)
        .args(["--check-reviews", "-", "--head", head]);
    if let Some(facts) = facts {
        std::fs::write(&path, facts.to_string()).map_err(|e| format!("write facts: {e}"))?;
        command.arg("--commit-facts").arg(&path);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn python3: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("stdin not piped")?
        .write_all(reviews.to_string().as_bytes())
        .map_err(|e| format!("write reviews: {e}"))?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("wait for verifier: {e}"));
    let _ = std::fs::remove_file(&path);
    output
}

/// `refusal` names the carry reason the log must give; `None` expects the carry.
fn check_carry(
    reviews: &Value,
    facts: &Value,
    head: &str,
    refusal: Option<&str>,
    what: &str,
) -> Result<(), String> {
    let output = run(reviews, Some(facts), head, &what.replace(' ', "-"))?;
    expect_outcome(&output, refusal.is_none(), what)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let named = stderr.lines().any(|line| match refusal {
        None => line.contains("carried to"),
        Some(why) => line.contains("main-merge carry:") && line.contains(why),
    });
    if named {
        Ok(())
    } else {
        Err(format!("{what}: log does not name {refusal:?}: {stderr}"))
    }
}

#[test]
fn clean_base_merge_carries_and_needs_the_facts() -> Result<(), String> {
    let (facts, h1) = chain(1);
    let mut marker = marker_at(H0);
    marker["id"] = json!(5_892_219_264_u64);
    let reviews = json!([marker]);
    let carried = run(&reviews, Some(&facts), &h1, "clean-merge-with-moved-hunk")?;
    expect_outcome(&carried, true, "clean merge with moved hunk")?;
    let log = String::from_utf8_lossy(&carried.stderr);
    assert!(
        log.contains(&format!("attestation for {H0} carried to {h1}"))
            && log.contains("COMMENTED review ID 5892219264"),
        "{log}"
    );
    // Control: the same reviews without commit facts still refuse the new head.
    expect_outcome(
        &run(&reviews, None, &h1, "no-facts")?,
        false,
        "no commit facts",
    )?;
    // The attested head itself still admits without the carry.
    expect_outcome(
        &run(&reviews, Some(&facts), H0, "attested-head")?,
        true,
        "attested head",
    )
}

#[test]
fn merge_shape_must_be_earlier_head_then_base_ancestor() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    let (base, h1) = chain(1);
    for (what, parents) in [
        ("single parent", json!([H0])),
        ("three parents", json!([H0, P1, MB])),
        ("short parent sha", json!([&H0[..12], P1])),
    ] {
        let mut facts = base.clone();
        facts["parents"][&h1] = parents;
        check_carry(&reviews, &facts, &h1, SHAPE, what)?;
    }
    // Swapped order: the PR head is not an ancestor of the base, so it cannot be
    // the merged-in parent.
    let mut facts = base.clone();
    facts["parents"][&h1] = json!([P1, H0]);
    facts["compare"][format!("{H0}...{BASE}")] = json!({"status": "diverged"});
    check_carry(&reviews, &facts, &h1, OFF_BASE, "swapped parents")?;
    for status in ["diverged", "behind"] {
        let mut facts = base.clone();
        facts["compare"][format!("{P1}...{BASE}")] = json!({"status": status});
        check_carry(
            &reviews,
            &facts,
            &h1,
            OFF_BASE,
            &format!("second parent {status}"),
        )?;
    }
    let mut facts = base.clone();
    facts["compare"][format!("{P1}...{h1}")]["merge_base_commit"]["sha"] = json!(MB);
    check_carry(
        &reviews,
        &facts,
        &h1,
        Some("does not start at the merged parent"),
        "after diff not rooted at merged parent",
    )
}

#[test]
fn earlier_attestation_must_still_be_effective() -> Result<(), String> {
    let (facts, h1) = chain(1);
    // H0 has no parents fact, so the walk stops there unread.
    check_carry(&json!([]), &facts, &h1, UNREAD, "no review at all")?;
    check_carry(
        &json!([marker_at(P1)]),
        &facts,
        &h1,
        UNREAD,
        "marker on another commit",
    )?;
    let later = |body| review("agent", "COMMENTED", H0, "2026-12-10T11:00:00Z", body);
    for (what, body) in [
        (
            "marker superseded by same login",
            "Looking again at the parser change.",
        ),
        ("marker withdrawn by negative", "REPAIR_REQUIRED"),
    ] {
        check_carry(
            &json!([marker_at(H0), later(body)]),
            &facts,
            &h1,
            SPOKEN,
            what,
        )?;
    }
    let native = review("other", "CHANGES_REQUESTED", H0, "2026-12-10T11:00:00Z", "");
    check_carry(
        &json!([marker_at(H0), native]),
        &facts,
        &h1,
        SPOKEN,
        "native changes requested",
    )
}

#[test]
fn any_statement_on_the_merge_head_blocks_the_carry() -> Result<(), String> {
    let (facts, h1) = chain(1);
    for (what, body) in [
        ("negative on merge head", "REPAIR_REQUIRED"),
        (
            "narrative on merge head",
            "The conflict resolution needs another look.",
        ),
    ] {
        check_carry(
            &json!([marker_at(H0), statement_at(&h1, body)]),
            &facts,
            &h1,
            SPOKEN,
            what,
        )?;
    }
    Ok(())
}

#[test]
fn any_change_beyond_hunk_numbers_refuses() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    let (base, h1) = chain(1);
    let key = format!("{P1}...{h1}");
    let edited_context = AFTER.replace(" ctx two", " ctx 2");
    let edited_add = AFTER.replace("+added line", "+added  line");
    for (what, files) in [
        (
            "evil merge adds a file",
            json!([
                file("src/a.rs", AFTER),
                file("src/b.rs", "@@ -1 +1,2 @@\n x\n+evil")
            ]),
        ),
        (
            "base edit next to hunk",
            json!([file("src/a.rs", &edited_context)]),
        ),
        (
            "conflict resolution edits the change",
            json!([file("src/a.rs", &edited_add)]),
        ),
        ("file renamed", json!([file("src/c.rs", AFTER)])),
        ("file dropped", json!([])),
    ] {
        let mut facts = base.clone();
        facts["compare"][&key]["files"] = files;
        check_carry(&reviews, &facts, &h1, DIFFERS, what)?;
    }
    let mut facts = base.clone();
    facts["compare"][&key]["files"][0]["status"] = json!("renamed");
    facts["compare"][&key]["files"][0]["previous_filename"] = json!("src/old.rs");
    check_carry(&reviews, &facts, &h1, DIFFERS, "status differs")
}

#[test]
fn truncated_or_unreadable_diffs_refuse() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    let (base, h1) = chain(1);
    let key = format!("{P1}...{h1}");
    let mut facts = base.clone();
    facts["compare"][&key]["files"][0]
        .as_object_mut()
        .ok_or("file entry")?
        .remove("patch");
    check_carry(&reviews, &facts, &h1, TRUNCATED, "patch omitted")?;
    let mut facts = base.clone();
    facts["compare"][&key]["files"][0]["additions"] = json!(40);
    check_carry(
        &reviews,
        &facts,
        &h1,
        TRUNCATED,
        "patch shorter than counts",
    )?;
    // Equal on both sides, but the API may have cut files past its cap.
    let many: Vec<Value> = (0..300)
        .map(|i| file(&format!("src/f{i}.rs"), AFTER))
        .collect();
    let mut facts = base.clone();
    facts["compare"][&key]["files"] = json!(many.clone());
    facts["compare"][format!("{P1}...{H0}")]["files"] = json!(many);
    check_carry(&reviews, &facts, &h1, TRUNCATED, "file list at API cap")?;
    let mut facts = base.clone();
    facts["compare"]
        .as_object_mut()
        .ok_or("compare map")?
        .remove(&format!("{P1}...{BASE}"));
    check_carry(&reviews, &facts, &h1, UNREAD, "missing compare fact")?;
    let malformed = json!({"parents": {}, "compare": {}});
    check_carry(
        &reviews,
        &malformed,
        &h1,
        Some("commit facts are malformed"),
        "facts without base",
    )
}

#[test]
fn carry_follows_at_most_five_merges() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    for (hops, outcome) in [
        (2, ADMIT),
        (5, ADMIT),
        (6, Some("no attested head within 5")),
    ] {
        let (facts, head) = chain(hops);
        check_carry(&reviews, &facts, &head, outcome, &format!("{hops} merges"))?;
    }
    // A statement on an intermediate merge head stops the walk there.
    let (facts, head) = chain(3);
    let statement = statement_at(&sha(0x201), "REPAIR_REQUIRED");
    check_carry(
        &json!([marker_at(H0), statement]),
        &facts,
        &head,
        SPOKEN,
        "statement mid-chain",
    )
}

/// The base did not touch src/a.rs: the patch keeps its line numbers and the
/// file is the same blob at both heads.
fn untouched() -> (Value, String) {
    let (mut facts, h1) = chain(1);
    facts["compare"][format!("{P1}...{h1}")]["files"] = json!([file("src/a.rs", BEFORE)]);
    facts["entries"][P1] = facts["entries"][MB].clone();
    facts["entries"][&h1] = facts["entries"][H0].clone();
    (facts, h1)
}

#[test]
fn file_modes_must_match_on_both_sides() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    let (facts, h1) = untouched();
    check_carry(&reviews, &facts, &h1, ADMIT, "untouched file, same blob")?;
    // The compare diff carries no mode, so +x on the merge head is invisible there.
    let mut flipped = facts.clone();
    flipped["entries"][&h1]["src/a.rs"][0] = json!("100755");
    check_carry(&reviews, &flipped, &h1, MODE, "untouched file gains +x")?;
    let (base, h1) = chain(1);
    let mut flipped = base.clone();
    flipped["entries"][&h1]["src/a.rs"][0] = json!("100755");
    check_carry(&reviews, &flipped, &h1, MODE, "base-touched file gains +x")?;
    let mut flipped = base.clone();
    flipped["entries"][P1]["src/a.rs"][0] = json!("100755");
    check_carry(
        &reviews,
        &flipped,
        &h1,
        Some("the base changed the file mode"),
        "base flips the mode",
    )?;
    let mut unread = base.clone();
    unread["entries"]
        .as_object_mut()
        .ok_or("entries map")?
        .remove(&h1);
    check_carry(
        &reviews,
        &unread,
        &h1,
        UNREAD,
        "no tree facts for the merge head",
    )
}

#[test]
fn hunk_must_sit_where_the_base_moved_it() -> Result<(), String> {
    let reviews = json!([marker_at(H0)]);
    // Untouched file: the same hunk text in another function shows up only as a
    // different blob at the merge head.
    let (facts, h1) = untouched();
    let mut relocated = facts.clone();
    relocated["entries"][&h1]["src/a.rs"][1] = json!("b-relocated");
    check_carry(
        &reviews,
        &relocated,
        &h1,
        Some("although the base did not touch it"),
        "untouched file, hunk relocated",
    )?;
    // Base-touched file: the base moved line 10 to 14, so a hunk at 30 is elsewhere.
    let (base, h1) = chain(1);
    let key = format!("{P1}...{h1}");
    let elsewhere = AFTER.replace("@@ -14,3 +14,4 @@", "@@ -30,3 +30,4 @@");
    let mut facts = base.clone();
    facts["compare"][&key]["files"] = json!([file("src/a.rs", &elsewhere)]);
    check_carry(
        &reviews,
        &facts,
        &h1,
        MOVED,
        "base-touched file, hunk relocated",
    )?;
    // The base's own hunk covers the PR hunk's lines, so their position is
    // undefined even though a plain shift of four would land them at 14.
    let mut facts = base.clone();
    facts["compare"][format!("{MB}...{P1}")]["files"] = json!([file(
        "src/a.rs",
        "@@ -9,3 +9,7 @@\n a\n+m1\n+m2\n+m3\n+m4\n b\n c"
    )]);
    check_carry(&reviews, &facts, &h1, MOVED, "base hunk overlaps PR hunk")?;
    let mut facts = base.clone();
    facts["compare"][format!("{MB}...{P1}")]["files"][0]
        .as_object_mut()
        .ok_or("main file")?
        .remove("patch");
    check_carry(
        &reviews,
        &facts,
        &h1,
        Some("cannot be read in full"),
        "base patch omitted",
    )
}
