//! Public-API cases for a changed condition that only chooses between
//! returned list literals (#20316).
//!
//! `tier(n)` returns `["gold", n]` or `["base", n]`. Editing its condition
//! can change index 0 of the result and nothing else: both lists hold two
//! elements and the same `n`. A test that reads only the length or the
//! shared element must read `weakly_exposed`; a test that reads index 0 or
//! the whole list keeps `exposed`. An owner body the reading cannot follow
//! keeps the reading main already gives.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-branch-lists-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classification of the one finding for the `if n > 5:` to
/// `if n >= 5:` edit of an owner whose remaining body is `rest`, under a
/// test whose body is `test`.
fn verdict(rest: &[&str], test: &str) -> Result<String, String> {
    edit_verdict(("n > 5", "n >= 5"), rest, test)
}

/// The same for the edit from the first condition to the second.
fn edit_verdict(
    (before, after): (&str, &str),
    rest: &[&str],
    test: &str,
) -> Result<String, String> {
    let rest: String = rest.iter().map(|line| format!("{line}\n")).collect();
    let before = format!("    if {before}:");
    let after = format!("    if {after}:");
    let owner = format!("def tier(n):\n{after}\n{rest}");
    let diff = format!(
        "diff --git a/plan.py b/plan.py\n--- a/plan.py\n+++ b/plan.py\n@@ -2,1 +2,1 @@\n-{before}\n+{after}\n"
    );
    let scratch = Scratch::create()?;
    scratch.write("plan.py", &owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_plan.py",
        &format!("from plan import tier\n\n\ndef test_tier():\n    {test}\n"),
    )?;
    scratch.write("change.diff", &diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

/// `["gold", n]` under the condition, `["base", n]` after it.
const TWO_LISTS: &[&str] = &["        return [\"gold\", n]", "    return [\"base\", n]"];

#[test]
fn a_read_the_returned_lists_share_does_not_observe_the_condition() -> Result<(), String> {
    // Each test passes before and after the edit.
    let weak: [(&str, &[&str], &str); 5] = [
        ("the length", TWO_LISTS, "assert len(tier(5)) == 2"),
        ("the shared element", TWO_LISTS, "assert tier(5)[1] == 5"),
        (
            "the shared element from the end",
            TWO_LISTS,
            "assert tier(5)[-1] == 5",
        ),
        (
            "an elif chain with an else",
            &[
                "        return [\"gold\", n, 1]",
                "    elif n > 2:",
                "        return [\"mid\", n, 2]",
                "    else:",
                "        return [\"base\", n, 3]",
            ],
            "assert tier(5)[1] == 5",
        ),
        (
            "a shared literal",
            &["        return [\"gold\", 0]", "    return [\"base\", 0]"],
            "assert tier(5)[1] == 0",
        ),
    ];
    for (name, rest, test) in weak {
        assert_eq!(verdict(rest, test)?, "weakly_exposed", "{name}");
    }
    // Each test fails after the edit.
    let exposed: [(&str, &[&str], &str); 3] = [
        (
            "the differing element",
            TWO_LISTS,
            "assert tier(5)[0] == \"base\"",
        ),
        (
            "the whole list",
            TWO_LISTS,
            "assert tier(5) == [\"base\", 5]",
        ),
        (
            "an index that differs in a later branch only",
            &[
                "        return [\"gold\", n, 1]",
                "    elif n > 2:",
                "        return [\"mid\", n, 2]",
                "    else:",
                "        return [\"base\", n, 3]",
            ],
            "assert tier(5)[2] == 2",
        ),
    ];
    for (name, rest, test) in exposed {
        assert_eq!(verdict(rest, test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn an_owner_body_the_reading_cannot_follow_keeps_its_verdict() -> Result<(), String> {
    // The reading refuses each of these bodies, so the oracle verdict stays.
    let unread: [(&str, &[&str], &str); 7] = [
        (
            "lists of different lengths",
            &[
                "        return [\"gold\", n, n]",
                "    return [\"base\", n]",
            ],
            "assert len(tier(5)) == 2",
        ),
        (
            "a path that returns no list",
            &["        return [\"gold\", n]", "    return None"],
            "assert tier(5) == None",
        ),
        (
            "a path that falls off the end",
            &["        return [\"gold\", n]"],
            "assert tier(5) == None",
        ),
        (
            "a statement between the returns",
            &[
                "        return [\"gold\", n]",
                "    n = n + 1",
                "    return [\"base\", n]",
            ],
            "assert tier(5)[1] == 6",
        ),
        (
            "a starred element",
            &[
                "        return [\"gold\", *\"ab\"]",
                "    return [\"base\", n]",
            ],
            "assert len(tier(5)) == 2",
        ),
        (
            "a shared element that is a call",
            &[
                "        return [\"gold\", ord(chr(n))]",
                "    return [\"base\", ord(chr(n))]",
            ],
            "assert tier(5)[1] == 5",
        ),
        (
            "a raise on one path",
            &["        raise ValueError(n)", "    return [\"base\", n]"],
            "assert len(tier(5)) == 2",
        ),
    ];
    for (name, rest, test) in unread {
        assert_eq!(verdict(rest, test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_condition_that_may_start_to_raise_keeps_its_verdict() -> Result<(), String> {
    let shared = "assert tier([3])[1] == [3]";
    let whole = "assert tier([3]) == [\"base\", [3]]";
    // The verdict kept is the one a check of the whole list gets. Which one
    // that is belongs to the rules for the condition itself.
    for edit in [
        // `[3][1]` raises, so the test fails after the edit.
        ("n[0] > 5", "n[1] > 5"),
        // `n[1]` is read only after the edit.
        ("n[0] > 5 and n[1] > 5", "n[0] > 5 or n[1] > 5"),
    ] {
        assert_eq!(
            edit_verdict(edit, TWO_LISTS, shared)?,
            edit_verdict(edit, TWO_LISTS, whole)?,
            "{edit:?}"
        );
    }
    // Both versions read the same operands.
    let edit = ("n[0] > 3", "n[0] >= 3");
    assert_eq!(edit_verdict(edit, TWO_LISTS, shared)?, "weakly_exposed");
    Ok(())
}
