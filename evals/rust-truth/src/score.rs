//! Joins `ripr check --format json` findings with a receipt. Classes come
//! from RIPR, truth from the receipt; neither is adjusted to fit the other.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What the project's tests did with wrong versions of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Truth {
    /// A wrong version of this line passes every test.
    Gap,
    /// The old lines pass every test too. That is a gap when the change was
    /// meant to alter behavior and right when it was a refactor or a speed-up.
    /// Only a reader knows which.
    Undone,
    /// Every wrong version tried on this line failed a test.
    Caught,
    /// The change on this line has no code in it.
    NoCode,
    /// Nothing narrower than a whole function or a larger hunk was settled.
    Undecided,
}

impl Truth {
    fn as_str(self) -> &'static str {
        match self {
            Self::Gap => "gap",
            Self::Undone => "undone_unnoticed",
            Self::Caught => "caught",
            Self::NoCode => "no_code",
            Self::Undecided => "undecided",
        }
    }
}

fn is_gap(verdict: &str) -> bool {
    matches!(verdict, "missed" | "in_no_test_program")
}

/// Tests that no longer compile notice a change as surely as one that fails.
fn is_noticed(verdict: &str) -> bool {
    matches!(verdict, "caught" | "tests_do_not_build")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn plain(path: &str) -> &str {
    path.strip_prefix("./").unwrap_or(path)
}

/// Truth for one line. A caught version clears a line only when it changes that
/// line alone: a test may have noticed a neighbour.
pub fn truth(receipt: &Value, file: &str, line: u64) -> (Truth, Vec<String>) {
    let list = |key: &str| receipt[key].as_array().map_or(&[][..], Vec::as_slice);
    let variants = list("variants");
    let unrun = list("lines_not_run")
        .iter()
        .find(|l| text(l, "file") == file && l["line"] == line);
    if unrun.is_some_and(|l| l["state"] == "not_run") {
        // One name for the whole block, so that its lines count as repeats.
        let block = unrun_blocks(receipt).into_iter().find(|b| {
            let (first, last) = (b["first_line"].as_u64(), b["last_line"].as_u64());
            text(b, "file") == file && first <= Some(line) && Some(line) <= last
        });
        let name = block.map_or_else(String::new, |b| text(&b, "name").to_string());
        return (Truth::Gap, vec![format!("not run: {name}")]);
    }
    let here: Vec<&Value> = variants
        .iter()
        .filter(|v| text(v, "file") == file)
        .filter(|v| {
            let first = v["first_line"].as_u64().unwrap_or(0);
            let last = v["last_line"].as_u64().unwrap_or(0);
            (first..=last).contains(&line)
        })
        .collect();
    let ids = |keep: &dyn Fn(&&Value) -> bool| -> Vec<String> {
        let kept = here.iter().copied().filter(keep);
        kept.map(|v| text(v, "id").to_string()).collect()
    };
    let old = |v: &Value| text(v, "kind") == "revert_hunk";
    let gaps = ids(&|v| is_gap(text(v, "verdict")) && !old(v));
    if !gaps.is_empty() {
        return (Truth::Gap, gaps);
    }
    let one_line =
        |v: &Value| text(v, "kind") != "function_body_mutant" && v["first_line"] == v["last_line"];
    let undone = ids(&|v| is_gap(text(v, "verdict")) && old(v));
    if !undone.is_empty() {
        return (Truth::Undone, undone);
    }
    let caught = ids(&|v| one_line(v) && is_noticed(text(v, "verdict")));
    if !caught.is_empty() {
        return (Truth::Caught, caught);
    }
    let blank = ids(&|v| matches!(text(v, "verdict"), "same_code" | "not_in_this_build"));
    if !blank.is_empty() {
        return (Truth::NoCode, blank);
    }
    (Truth::Undecided, Vec::new())
}

fn claim(class: &str) -> &'static str {
    match class {
        "exposed" => "says_tested",
        "weakly_exposed" | "reachable_unrevealed" | "no_static_path" => "says_gap",
        _ => "cannot_tell",
    }
}

/// The reader-facing name of one claim/truth pair.
fn outcome(claim: &str, truth: Truth) -> &'static str {
    match (claim, truth) {
        ("says_gap", Truth::Gap) => "actionable_gap",
        ("says_gap", Truth::Caught) => "misleading_gap",
        ("says_tested", Truth::Gap) => "false_credit",
        ("says_tested", Truth::Caught) => "right_credit",
        ("cannot_tell", Truth::Gap) => "unresolved_real_gap",
        ("cannot_tell", Truth::Caught) => "unresolved_tested",
        (_, Truth::Undone) => "undone_unnoticed",
        (_, Truth::NoCode) => "line_without_code",
        _ => "no_truth",
    }
}

/// RIPR marks rows about the old side; their line is not a line of the head.
fn is_removed(finding: &Value) -> bool {
    matches!(
        text(finding, "source_currentness"),
        "base_deleted" | "moved_or_renamed"
    )
}

/// Refuses a receipt that no answer may be read from.
pub fn usable(receipt: &Value) -> Result<(), String> {
    if receipt["schema"] != "rust-truth/1" {
        return Err("not a rust-truth/1 receipt".to_string());
    }
    if receipt["restored"] != true {
        return Err("the head version did not come back; this receipt is no use".to_string());
    }
    Ok(())
}

/// Lines of two different versions must not be matched. Every commit the check
/// output names must be the receipt's. `None` when it does not name both, or is
/// about a working tree and not a commit.
fn same_versions(receipt: &Value, check: &Value) -> Result<Option<bool>, String> {
    let mut sure = check.pointer("/head/source") == Some(&json!("commit"));
    let pairs = [
        ("head", check.pointer("/head/commit")),
        ("base", check.get("base_commit")),
    ];
    for (side, named) in pairs {
        let Some(named) = named.and_then(Value::as_str) else {
            sure = false;
            continue;
        };
        let ours = text(&receipt["subject"], side);
        if named != ours {
            return Err(format!(
                "the check output is about {side} {named}, the receipt about {ours}"
            ));
        }
    }
    Ok(sure.then_some(true))
}

pub fn score(receipt: &Value, check: &Value) -> Result<Value, String> {
    usable(receipt)?;
    let same = same_versions(receipt, check)?;
    let variants = receipt["variants"]
        .as_array()
        .ok_or("receipt has no variants")?;
    let findings = check["findings"]
        .as_array()
        .ok_or("check output has no findings")?;
    let mut rows = Vec::new();
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut repeats = 0u64;
    for finding in findings {
        let file = plain(
            finding
                .pointer("/probe/file")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let line = finding
            .pointer("/probe/line")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let class = text(finding, "classification");
        let removed = is_removed(finding);
        let (found, ids) = if removed {
            (Truth::Undecided, Vec::new())
        } else {
            truth(receipt, file, line)
        };
        let outcome = if removed {
            "removed_code"
        } else {
            outcome(claim(class), found)
        };
        // Two rows with one answer: the same variants settle both, or both
        // sit on one line.
        let key = if ids.is_empty() {
            format!("{file}:{line}")
        } else {
            ids.join(",")
        };
        let repeat = !seen.insert((file.to_string(), key));
        repeats += u64::from(repeat);
        *counts.entry(outcome).or_default() += 1;
        rows.push(json!({
            "id": finding["id"], "file": file, "line": line, "class": class,
            "outcome": outcome, "truth": found.as_str(), "repeat": repeat, "variants": ids,
        }));
    }
    let first_gap = rows
        .iter()
        .filter(|row| row["outcome"] != "removed_code")
        .find(|row| claim(text(row, "class")) == "says_gap")
        .map(|row| row["outcome"].clone());
    let verdicts = variants.iter().fold(BTreeMap::new(), |mut all, v| {
        *all.entry(format!("{}:{}", text(v, "kind"), text(v, "verdict")))
            .or_insert(0u64) += 1;
        all
    });
    Ok(json!({
        "schema": "rust-truth-score/1",
        "subject": receipt["subject"],
        // Null: the check output does not say enough to be sure.
        "same_versions": same,
        "findings": rows.len(), "repeats": repeats, "outcomes": counts,
        "first_claimed_gap": first_gap, "variants": verdicts, "rows": rows,
    }))
}

/// Runs of changed lines that no test executes, as cards of their own. Lines
/// apart by at most two (a brace, a blank line) belong together.
fn unrun_blocks(receipt: &Value) -> Vec<Value> {
    let mut blocks: Vec<Value> = Vec::new();
    let lines = receipt["lines_not_run"].as_array().into_iter().flatten();
    for line in lines.filter(|l| l["state"] == "not_run") {
        let (file, at) = (text(line, "file"), line["line"].as_u64().unwrap_or(0));
        if let Some(last) = blocks.last_mut()
            && text(last, "file") == file
            && last["last_line"].as_u64().is_some_and(|l| at <= l + 3)
        {
            last["last_line"] = json!(at);
        } else {
            blocks.push(
                json!({"kind": "unrun_lines", "verdict": "missed", "file": file,
                "first_line": at, "last_line": at}),
            );
        }
    }
    for block in &mut blocks {
        let (first, last) = (&block["first_line"], &block["last_line"]);
        block["name"] = json!(format!("{}:{first}-{last}", text(block, "file")));
    }
    blocks
}

/// At most `limit` specific gaps, one per place, best evidence first: a small
/// wrong edit, then code no test runs, then a statement taken out, then a
/// whole function. The change undone is no card: it names no wrong behavior,
/// and it should pass for a refactor. See [`undone_note`].
pub fn cards(receipt: &Value, limit: usize) -> Vec<Value> {
    let rank = |v: &Value| match text(v, "kind") {
        "expression_mutant" => 0,
        "unrun_lines" => 1,
        // Often a guard whose job a later call does too.
        "deleted_statement" => 2,
        _ => 3,
    };
    let blocks = unrun_blocks(receipt);
    let mut gaps: Vec<&Value> = receipt["variants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| is_gap(text(v, "verdict")) && !text(v, "kind").starts_with("revert"))
        .chain(&blocks)
        .collect();
    gaps.sort_by_key(|v| {
        // A line some test already runs needs one assertion, not a new setup.
        let reached = v["reached_by"]
            .as_array()
            .is_some_and(|tests| !tests.is_empty());
        (
            rank(v),
            !reached,
            text(v, "file").to_string(),
            v["first_line"].as_u64(),
        )
    });
    let mut places: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut picked = Vec::new();
    for gap in gaps {
        if picked.len() >= limit {
            break;
        }
        let first = gap["first_line"].as_u64().unwrap_or(0);
        let last = gap["last_line"].as_u64().unwrap_or(first);
        let file = text(gap, "file").to_string();
        if (first..=last).any(|line| places.contains(&(file.clone(), line))) {
            continue;
        }
        places.extend((first..=last).map(|line| (file.clone(), line)));
        picked.push(gap.clone());
    }
    picked
}

/// The input on which a swapped operator gives another answer.
fn differs_when(name: &str) -> Option<&'static str> {
    let (_, swap) = name.split_once(": replace ")?;
    let (from, to) = swap.split_once(" with ")?;
    let to = to.split(" in ").next()?;
    match (from, to) {
        ("<", "<=") | ("<=", "<") | (">", ">=") | (">=", ">") => Some("both sides are equal"),
        ("&&", "||") | ("||", "&&") => Some("exactly one side is true"),
        _ => None,
    }
}

/// One line when old code passes every test.
fn undone_note(receipt: &Value) -> Option<String> {
    let of = |kind: &str| -> Vec<&Value> {
        let variants = receipt["variants"].as_array().into_iter().flatten();
        variants.filter(|v| text(v, "kind") == kind).collect()
    };
    let passes = |v: &&&Value| is_gap(text(v, "verdict"));
    let (whole, hunks) = (of("revert_change"), of("revert_hunk"));
    let undone: Vec<&str> = hunks
        .iter()
        .filter(passes)
        .map(|v| text(v, "name"))
        .collect();
    let what = if whole.iter().any(|v| passes(&v)) || (hunks.len() == 1 && !undone.is_empty()) {
        let some = |key: &str| receipt[key].as_array().is_some_and(|all| !all.is_empty());
        if some("deleted_files") || some("changed_files_outside_selection") {
            // A deleted file does not come back, and other packages stay.
            "The change can be undone in the files tried here and every test still passes."
        } else {
            "The whole change can be undone and every test still passes."
        }
        .to_string()
    } else {
        let places: Vec<&str> = undone
            .iter()
            .filter_map(|n| Some(n.split_once(": ")?.0))
            .collect();
        if places.is_empty() {
            return None;
        }
        format!(
            "Undone alone, these lines change no test result: {}.",
            places.join(", ")
        )
    };
    Some(format!(
        "{what}\n  Right for a refactor or speed-up; otherwise a test is missing.\n"
    ))
}

pub fn render(cards: &[Value], receipt: &Value) -> String {
    let stable = receipt["tests"]["stable"].as_u64().unwrap_or(0);
    let doc = receipt["tests"]["stable_doctests"].as_u64().unwrap_or(0);
    let scope = if receipt["tests"]["doctests"] == "included" {
        format!("{stable} tests and {doc} doc tests")
    } else {
        format!("{stable} tests (doc tests not run)")
    };
    let mut end = undone_note(receipt).unwrap_or_default();
    let open = receipt["lines_not_run"].as_array().into_iter().flatten();
    let open = open.filter(|line| line["state"] == "open").count();
    if open > 0 {
        end.push_str(&format!(
            "No test is seen to run {open} changed lines, but coverage may be blind there.\n"
        ));
    }
    if receipt["coverage"]["state"] == "unavailable" {
        let why = text(&receipt["coverage"], "why")
            .lines()
            .next()
            .unwrap_or_default();
        end.push_str(&format!("Lines no test runs are not known: {why}\n"));
    }
    if cards.is_empty() {
        let variants = receipt["variants"].as_array().into_iter().flatten();
        let (mut caught, mut silent, mut hung) = (0, 0, 0);
        // The whole change put back has its own line at the end.
        let specific = variants.filter(|v| text(v, "kind") != "revert_change");
        for verdict in specific.map(|v| text(v, "verdict")) {
            caught += usize::from(is_noticed(verdict));
            silent += usize::from(!is_noticed(verdict) && !is_gap(verdict));
            hung += usize::from(verdict == "timeout");
        }
        // The caller may have asked for no cards.
        let hidden = self::cards(receipt, usize::MAX).len();
        let first = match caught {
            _ if hidden > 0 => format!("Gaps found but not shown: {hidden}. See --limit."),
            0 => "No wrong version was caught, and no specific one was missed.".to_string(),
            n => format!("Specific wrong versions caught: {n}. Missed: none ({scope})."),
        };
        return format!(
            "{first}\nNo answer: {silent}, {hung} of them because the tests ran out of time.\n\
             Mistakes that were not tried may still go unnoticed.\n{end}"
        );
    }
    let mut out = String::new();
    for card in cards {
        let name = text(card, "name");
        if text(card, "kind") == "unrun_lines" {
            out.push_str(&format!("Changed code no test runs: {name}\n"));
            out.push_str(&format!("  Why: none of {scope} executes these lines.\n\n"));
            continue;
        }
        out.push_str(&format!("Wrong version nobody noticed: {name}\n"));
        if text(card, "verdict") == "in_no_test_program" {
            out.push_str("  Why: no test program contains this code.\n");
        } else {
            out.push_str(&format!(
                "  Why: with it in place, all of {scope} still pass.\n"
            ));
        }
        if let Some(when) = differs_when(name) {
            out.push_str(&format!(
                "  Input that tells them apart: one where {when}.\n"
            ));
        }
        let nearby = card["reached_by"]
            .as_array()
            .and_then(|t| t.first())
            .and_then(Value::as_str);
        match nearby {
            Some(test) => out.push_str(&format!("  Nearest test (runs this code): {test}\n")),
            None if receipt["coverage"]["state"] == "measured" => {
                out.push_str("  Nearest test: none runs this code.\n");
            }
            None => {}
        }
        out.push_str(&format!(
            "  Check a new test against it: --only {:?}\n\n",
            name
        ));
    }
    out + &end
}

/// Whether a repaired tree closes a gap that the first receipt found. A new or
/// stronger test must fail for it, and no earlier test may be gone.
pub fn verify_repair(before: &Value, after: &Value) -> Result<Value, String> {
    for key in [
        "/subject/head",
        "/subject/base",
        "/build/rustc",
        "/build/selection",
        "/build/environment",
        "/tests/doctests",
    ] {
        if before.pointer(key) != after.pointer(key) {
            return Err(format!("the receipts differ in {key}"));
        }
    }
    usable(before)?;
    usable(after)?;
    let names = |receipt: &Value| -> BTreeSet<String> {
        let targets = receipt["tests"]["names"].as_object().into_iter().flatten();
        let docs = receipt["tests"]["doc_names"]
            .as_array()
            .into_iter()
            .flatten();
        let docs = docs
            .filter_map(Value::as_str)
            .map(|name| format!("doc {name}"));
        targets
            .flat_map(|(label, names)| {
                let names = names.as_array().into_iter().flatten();
                names
                    .filter_map(Value::as_str)
                    .map(move |name| format!("{label} {name}"))
            })
            .chain(docs)
            .collect()
    };
    if let Some(gone) = names(before).difference(&names(after)).next() {
        return Err(format!(
            "{gone} passed before and is gone or no longer passes"
        ));
    }
    let verdicts = |receipt: &Value| -> BTreeMap<String, Value> {
        let variants = receipt["variants"].as_array();
        variants
            .into_iter()
            .flatten()
            .map(|v| (text(v, "id").to_string(), v.clone()))
            .collect()
    };
    let (was, now) = (verdicts(before), verdicts(after));
    let unrun = |receipt: &'_ Value| -> BTreeSet<(String, u64)> {
        let lines = receipt["lines_not_run"].as_array().into_iter().flatten();
        lines
            .filter(|l| l["state"] == "not_run")
            .map(|l| (text(l, "file").to_string(), l["line"].as_u64().unwrap_or(0)))
            .collect()
    };
    let (old_lines, new_lines) = (unrun(before), unrun(after));
    let old_unrun: BTreeSet<(&str, u64)> = old_lines
        .iter()
        .map(|(file, line)| (file.as_str(), *line))
        .collect();
    let newly_run: Vec<String> = if after["coverage"]["state"] == "measured" {
        let gone = old_lines.difference(&new_lines);
        gone.map(|(file, line)| format!("{file}:{line}")).collect()
    } else {
        Vec::new()
    };
    let mut closed = Vec::new();
    let mut open = Vec::new();
    let mut undone = Vec::new();
    let mut incomparable = Vec::new();
    let mut lost = Vec::new();
    for (id, after) in &now {
        let Some(before) = was.get(id) else {
            continue;
        };
        let (from, to) = (text(before, "verdict"), text(after, "verdict"));
        let row = json!({"id": id, "name": after["name"], "noticed_by": after["noticed_by"]});
        // A version that no test program held is a gap where coverage agrees.
        let first = after["first_line"].as_u64().unwrap_or(0);
        let last = after["last_line"].as_u64().unwrap_or(0);
        let was_gap = is_gap(from)
            || (from == "no_program_difference"
                && (first..=last).any(|line| old_unrun.contains(&(text(after, "file"), line))));
        // Old code that no longer compiles against a new test shows only that
        // the test names something new. An empty test does that too.
        let failed = after["noticed_by"]
            .as_array()
            .is_some_and(|t| !t.is_empty());
        if was_gap && to == "caught" && failed {
            closed.push(row);
        } else if was_gap && matches!(to, "unviable" | "tests_do_not_build") {
            // It cannot be built beside the new test, so nothing compares it.
            incomparable.push(row);
        } else if was_gap && text(after, "kind").starts_with("revert") {
            // Right for a refactor, so it is not held against the repair.
            undone.push(row);
        } else if was_gap {
            open.push(row);
        } else if is_noticed(from) && is_gap(to) {
            lost.push(row);
        }
    }
    // A filter or the time budget may leave out what a test noticed before.
    let not_rerun: Vec<&str> = was
        .iter()
        .filter(|(_, before)| is_noticed(text(before, "verdict")))
        .filter(|(id, _)| {
            now.get(*id)
                .is_none_or(|after| text(after, "verdict") == "not_run_budget")
        })
        .map(|(_, before)| text(before, "name"))
        .collect();
    Ok(json!({
        "schema": "rust-truth-repair/1",
        "new_tests_not_counted": after["tests"]["unstable_or_failing_at_head"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|name| {
                let old = before["tests"]["unstable_or_failing_at_head"].as_array();
                !old.is_some_and(|old| old.contains(name))
            })
            .collect::<Vec<_>>(),
        "closed": closed, "still_open": open, "still_undone_unnoticed": undone,
        "cannot_be_compared": incomparable, "lost": lost,
        // Running a line is not noticing a mistake on it, so this alone
        // accepts nothing.
        "newly_run": newly_run,
        "noticed_before_but_not_rerun": not_rerun,
        "accepted": !closed.is_empty() && lost.is_empty() && not_rerun.is_empty() && after["restored"] == true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(kind: &str, first: u64, last: u64, verdict: &str) -> Value {
        json!({"id": format!("{kind}{first}{verdict}"), "kind": kind, "file": "src/a.rs",
            "name": format!("src/a.rs:{first}:1: replace < with <= in f"),
            "first_line": first, "last_line": last, "verdict": verdict})
    }

    fn receipt(variants: Vec<Value>) -> Value {
        json!({"schema": "rust-truth/1", "restored": true, "variants": variants,
            "subject": {"head": "h"}, "tests": {"stable": 1, "names": {"t": ["old"]}}})
    }

    #[test]
    fn a_hunk_noticed_as_a_whole_does_not_clear_its_lines() {
        let all = receipt(vec![variant("revert_hunk", 1, 9, "caught")]);
        assert_eq!(truth(&all, "src/a.rs", 4).0, Truth::Undecided);
        let one = receipt(vec![variant("revert_hunk", 4, 4, "caught")]);
        assert_eq!(truth(&one, "src/a.rs", 4).0, Truth::Caught);
    }

    #[test]
    fn an_undone_hunk_is_its_own_answer_and_beats_a_caught_neighbour() {
        let all = receipt(vec![
            variant("revert_hunk", 1, 9, "missed"),
            variant("expression_mutant", 4, 4, "caught"),
        ]);
        assert_eq!(truth(&all, "src/a.rs", 4).0, Truth::Undone);
    }

    #[test]
    fn unsettled_verdicts_are_no_truth() {
        for verdict in [
            "unviable",
            "timeout",
            "flaky",
            "inconclusive",
            "not_run_budget",
        ] {
            let all = receipt(vec![variant("expression_mutant", 4, 4, verdict)]);
            assert_eq!(truth(&all, "src/a.rs", 4).0, Truth::Undecided, "{verdict}");
        }
    }

    #[test]
    fn scores_each_claim_against_the_receipt() -> Result<(), String> {
        let receipt = receipt(vec![
            variant("expression_mutant", 1, 1, "missed"),
            variant("expression_mutant", 2, 2, "caught"),
        ]);
        let finding = |line: u64, class: &str| {
            json!({"id": "x", "classification": class,
            "probe": {"file": "./src/a.rs", "line": line}})
        };
        let check = json!({"findings": [
            json!({"classification": "weakly_exposed", "source_currentness": "base_deleted",
                "probe": {"file": "src/a.rs", "line": 1}}),
            finding(2, "weakly_exposed"), finding(1, "weakly_exposed"), finding(1, "exposed"),
            finding(2, "static_unknown"), finding(7, "no_static_path"),
        ]});
        let score = score(&receipt, &check)?;
        assert_eq!(
            score["outcomes"],
            json!({"misleading_gap": 1, "actionable_gap": 1,
            "false_credit": 1, "unresolved_tested": 1, "no_truth": 1, "removed_code": 1})
        );
        assert_eq!(score["first_claimed_gap"], "misleading_gap");
        assert_eq!(score["repeats"], 2, "{score:#}");
        Ok(())
    }

    #[test]
    fn a_version_over_several_lines_clears_none_of_them() {
        for kind in ["expression_mutant", "deleted_statement"] {
            let all = receipt(vec![variant(kind, 4, 6, "caught")]);
            assert_eq!(truth(&all, "src/a.rs", 5).0, Truth::Undecided, "{kind}");
        }
    }

    #[test]
    fn a_repair_that_loses_another_answer_is_not_accepted() -> Result<(), String> {
        let before = receipt(vec![
            variant("expression_mutant", 1, 1, "missed"),
            variant("expression_mutant", 2, 2, "caught"),
        ]);
        let mut after = before.clone();
        after["variants"][0]["verdict"] = json!("caught");
        after["variants"][0]["noticed_by"] = json!(["t new"]);
        assert_eq!(verify_repair(&before, &after)?["accepted"], true);
        after["variants"][1]["verdict"] = json!("missed");
        assert_eq!(verify_repair(&before, &after)?["accepted"], false);
        // Not run again, for want of time or because of a filter: not accepted.
        after["variants"][1]["verdict"] = json!("not_run_budget");
        assert_eq!(verify_repair(&before, &after)?["accepted"], false);
        after["variants"].as_array_mut().ok_or("no list")?.pop();
        let filtered = verify_repair(&before, &after)?;
        assert_eq!(filtered["accepted"], false);
        assert_eq!(
            filtered["noticed_before_but_not_rerun"],
            json!(["src/a.rs:2:1: replace < with <= in f"])
        );
        Ok(())
    }

    #[test]
    fn a_receipt_whose_tree_was_not_restored_is_refused() {
        let mut bad = receipt(vec![]);
        bad["restored"] = json!(false);
        assert!(score(&bad, &json!({"findings": []})).is_err());
    }

    #[test]
    fn cards_never_name_an_unsettled_or_caught_version() {
        let receipt = receipt(vec![
            variant("expression_mutant", 1, 1, "caught"),
            variant("expression_mutant", 2, 2, "timeout"),
            variant("revert_hunk", 3, 5, "missed"),
            variant("deleted_statement", 4, 4, "missed"),
        ]);
        let picked = cards(&receipt, 2);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0]["first_line"], 4);
    }

    #[test]
    fn lines_no_test_runs_are_one_gap_but_open_ones_are_not() {
        let mut receipt = receipt(vec![]);
        let line =
            |line: u64, state: &str| json!({"file": "src/a.rs", "line": line, "state": state});
        receipt["lines_not_run"] = json!([
            line(3, "not_run"),
            line(5, "not_run"),
            line(20, "maybe_doctest")
        ]);
        let whole = (Truth::Gap, vec!["not run: src/a.rs:3-5".to_string()]);
        assert_eq!(truth(&receipt, "src/a.rs", 3), whole);
        assert_eq!(truth(&receipt, "src/a.rs", 5), whole);
        assert_eq!(truth(&receipt, "src/a.rs", 20).0, Truth::Undecided);
        let picked = cards(&receipt, 5);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0]["name"], "src/a.rs:3-5");
    }

    #[test]
    fn nothing_tried_is_not_reported_as_caught() {
        let unviable = receipt(vec![variant("expression_mutant", 4, 4, "unviable")]);
        assert!(render(&cards(&unviable, 2), &unviable).starts_with("No wrong version was caught"));
        let caught = receipt(vec![variant("expression_mutant", 4, 4, "caught")]);
        let said = render(&cards(&caught, 2), &caught);
        assert!(said.contains("caught: 1. Missed: none"), "{said}");
        assert!(said.contains("No answer: 0"), "{said}");
    }

    #[test]
    fn a_change_that_can_be_undone_is_said_beside_a_clean_result() {
        let mut receipt = receipt(vec![
            variant("expression_mutant", 1, 1, "caught"),
            variant("revert_hunk", 1, 1, "unviable"),
            variant("revert_change", 0, 0, "missed"),
        ]);
        let said = render(&cards(&receipt, 2), &receipt);
        assert!(said.contains("caught: 1. Missed: none"), "{said}");
        let mut gap = receipt.clone();
        gap["variants"][0] = variant("expression_mutant", 3, 3, "missed");
        let none = render(&cards(&gap, 0), &gap);
        assert!(none.contains("Gaps found but not shown: 1"), "{none}");
        let one = render(&cards(&gap, 1), &gap);
        assert!(one.contains("Wrong version nobody noticed"), "{one}");
        assert!(said.contains("The whole change can be undone"), "{said}");
        for key in ["deleted_files", "changed_files_outside_selection"] {
            let mut part = receipt.clone();
            part[key] = json!(["src/bin/old.rs"]);
            let said = render(&cards(&part, 2), &part);
            assert!(said.contains("undone in the files tried here"), "{said}");
        }
        receipt["variants"][2]["verdict"] = json!("tests_do_not_build");
        let said = render(&cards(&receipt, 2), &receipt);
        assert!(!said.contains("undone"), "{said}");
        assert!(said.contains("caught: 1. Missed: none"), "{said}");
    }

    #[test]
    fn check_output_about_other_commits_is_refused() -> Result<(), String> {
        let mut receipt = receipt(vec![variant("expression_mutant", 1, 1, "missed")]);
        receipt["subject"] = json!({"head": "h", "base": "b"});
        let check = |head: &str, base: &str, source: &str| {
            json!({"findings": [], "base_commit": base,
                "head": {"source": source, "commit": head}})
        };
        assert_eq!(
            score(&receipt, &check("h", "b", "commit"))?["same_versions"],
            true
        );
        assert!(score(&receipt, &check("other", "b", "commit")).is_err());
        assert!(score(&receipt, &check("h", "other", "commit")).is_err());
        let loose = score(&receipt, &check("h", "b", "working_tree"))?;
        assert_eq!(loose["same_versions"], Value::Null);
        assert!(score(&receipt, &check("h", "other", "working_tree")).is_err());
        let half = json!({"findings": [], "base_commit": "other"});
        assert!(score(&receipt, &half).is_err());
        let half = json!({"findings": [], "base_commit": "b"});
        assert_eq!(score(&receipt, &half)?["same_versions"], Value::Null);
        Ok(())
    }

    #[test]
    fn code_no_test_runs_comes_before_a_statement_taken_out() {
        let mut receipt = receipt(vec![variant("deleted_statement", 1, 1, "missed")]);
        receipt["lines_not_run"] = json!([{"file": "src/a.rs", "line": 9, "state": "not_run"}]);
        let kinds: Vec<Value> = cards(&receipt, 2)
            .iter()
            .map(|c| c["kind"].clone())
            .collect();
        assert_eq!(kinds, ["unrun_lines", "deleted_statement"]);
        assert_eq!(cards(&receipt, 1).len(), 1);
        assert!(cards(&receipt, 0).is_empty());
    }

    #[test]
    fn a_repair_needs_a_closed_gap_and_no_missing_test() -> Result<(), String> {
        let before = receipt(vec![variant("expression_mutant", 1, 1, "missed")]);
        let mut after = before.clone();
        assert_eq!(verify_repair(&before, &after)?["accepted"], false);
        after["variants"][0]["verdict"] = json!("tests_do_not_build");
        assert_eq!(verify_repair(&before, &after)?["accepted"], false);
        after["variants"][0]["verdict"] = json!("caught");
        after["variants"][0]["noticed_by"] = json!(["t new"]);
        assert_eq!(verify_repair(&before, &after)?["accepted"], true);
        after["tests"]["unstable_or_failing_at_head"] = json!(["t flicker"]);
        let named = verify_repair(&before, &after)?["new_tests_not_counted"].clone();
        assert_eq!(named, json!(["t flicker"]));
        // As many tests as before, but the old one is gone.
        after["tests"]["names"]["t"] = json!(["new"]);
        assert!(verify_repair(&before, &after).is_err());
        after["tests"]["names"]["t"] = json!(["new", "old"]);
        assert!(verify_repair(&before, &after).is_ok());
        for (part, key) in [
            ("subject", "head"),
            ("subject", "base"),
            ("tests", "doctests"),
            ("build", "environment"),
        ] {
            let mut other = after.clone();
            other[part][key] = json!("other");
            assert!(verify_repair(&before, &other).is_err(), "{key}");
        }
        let mut documented = before.clone();
        documented["tests"]["doc_names"] = json!(["src/a.rs - f #1"]);
        assert!(verify_repair(&documented, &after).is_err());
        let mut lost = before.clone();
        lost["restored"] = json!(false);
        assert!(verify_repair(&lost, &after).is_err());
        after["restored"] = json!(false);
        assert!(verify_repair(&before, &after).is_err());
        Ok(())
    }

    #[test]
    fn running_unrun_code_is_reported_but_only_noticing_is_accepted() -> Result<(), String> {
        let mut before = receipt(vec![variant("revert_hunk", 1, 9, "no_program_difference")]);
        before["lines_not_run"] = json!([{"file": "src/a.rs", "line": 4, "state": "not_run"}]);
        let mut after = before.clone();
        after["lines_not_run"] = json!([]);
        after["coverage"] = json!({"state": "measured"});
        after["variants"][0]["verdict"] = json!("missed");
        let ran = verify_repair(&before, &after)?;
        assert_eq!(
            (&ran["accepted"], &ran["newly_run"]),
            (&json!(false), &json!(["src/a.rs:4"]))
        );
        after["variants"][0]["verdict"] = json!("caught");
        after["variants"][0]["noticed_by"] = json!(["t new"]);
        assert_eq!(verify_repair(&before, &after)?["accepted"], true);
        Ok(())
    }
}
