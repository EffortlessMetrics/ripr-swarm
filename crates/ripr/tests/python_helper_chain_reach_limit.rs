//! A Python owner reached only through a helper call chain says so (#18015).
//!
//! python-slugify's `_numeric_reference` is called from a lambda inside
//! `_decode_entities`, which `slugify` calls. A test that calls `slugify`
//! reaches the changed guard by an established call chain, but ripr grades no
//! assertion through that chain, so every row keeps an ungraded oracle. The
//! finding must state that unsupported shape rather than call the link
//! heuristic, and must keep the heuristic wording where no call chain exists.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const BASE: &str = "import re

PATTERN = re.compile(r\"&#(\\d+);\")


def _ref(match):
    value = int(match.group(1))
    if 0xD800 <= value <= 0xDFFF:
        return match.group(0)
    return chr(value)


def _decode(text):
    return PATTERN.sub(lambda m: _ref(m), text)


def slugify(text):
    return _decode(text)
";

const CHAIN_TEST: &str = "from src.slug import slugify


def test_invalid_entities_do_not_cancel_neighbors():
    for invalid, expected in ((\"&#55296;\", \"55296\"), (\"&#57343;\", \"57343\")):
        assert slugify(\"a \" + invalid + \" b\") == \"a \" + expected + \" b\"
";

const DIRECT_TEST: &str = "from src.slug import _ref


def test_ref_keeps_surrogate_text():
    class Match:
        def group(self, index):
            return \"57343\" if index == 1 else \"&#57343;\"

    assert _ref(Match()) == \"&#57343;\"
";

/// A test that never calls into the module.
const NO_CALL_TEST: &str = "def test_slug_name_only():
    assert 1 + 1 == 2
";

/// A same-stem link (`tests/test_slug.py` for `src/slug.py`) that references the
/// owner without calling it: a name-proximity row beside the chain test.
const SAME_STEM_TEST: &str = "import src.slug


def test_ref_name_only():
    ref = src.slug._ref
    assert ref is not None
";

/// A test that reaches the owner through a value helper in its own file: a
/// `helper_owner_call` row that survives beside a name-proximity row.
const VALUE_HELPER_TEST: &str = "from src.slug import _ref


def _decoded():
    return _ref(None)


def test_decoded_value():
    assert _decoded() == \"x\"
";

fn workspace(label: &str, test_name: &str, test_source: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-helper-chain-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let head = BASE.replace("0xD800 <= value <= 0xDFFF", "0xD800 <= value < 0xDFFF");
    let mut hunk = String::new();
    let mut lines = 0usize;
    for (before, after) in BASE.lines().zip(head.lines()) {
        lines += 1;
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    let diff = format!(
        "diff --git a/src/slug.py b/src/slug.py\nindex 0000000..1111111 100644\n--- a/src/slug.py\n+++ b/src/slug.py\n@@ -1,{lines} +1,{lines} @@\n{hunk}"
    );
    for (path, text) in [
        ("src/slug.py", head.as_str()),
        (test_name, test_source),
        ("change.diff", diff.as_str()),
    ] {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

/// The finding for the changed guard.
struct Finding {
    missing: Vec<String>,
    reach_state: String,
    reach_summary: String,
    relations: Vec<String>,
}

fn finding(root: &Path) -> Result<Finding, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
    if findings.len() != 1 {
        return Err(format!(
            "expected one finding, got {}:\n{stdout}",
            findings.len()
        ));
    }
    let finding = &findings[0];
    let strings = |value: Option<&serde_json::Value>| -> Vec<String> {
        value
            .and_then(serde_json::Value::as_array)
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let reach = finding.get("ripr").and_then(|ripr| ripr.get("reach"));
    let text = |key: &str| {
        reach
            .and_then(|reach| reach.get(key))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(Finding {
        missing: strings(finding.get("missing")),
        reach_state: text("state"),
        reach_summary: text("summary"),
        relations: strings(finding.get("evidence"))
            .into_iter()
            .filter(|line| line.starts_with("related_test_relation:"))
            .collect(),
    })
}

#[test]
fn helper_chain_only_reach_states_the_unsupported_shape() -> Result<(), String> {
    let root = workspace("chain", "tests/test_decode.py", CHAIN_TEST)?;
    let found = finding(&root)?;
    let joined = found.missing.join("\n");
    assert!(
        joined.contains("No related Python test calls `_ref` directly")
            && joined.contains("only through helper calls (for example `test_invalid_entities_do_not_cancel_neighbors`)")
            && joined.contains("does not grade assertions through that chain (unsupported shape)")
            && joined.contains("it cannot tell whether they notice this change; check those tests first")
            && joined.contains("only if none does"),
        "the helper-chain limitation must be stated: {:?}",
        found.missing
    );
    assert!(
        !joined.contains("Only heuristic Python test links") && !joined.contains("established"),
        "the text must neither call the link heuristic nor claim established reach: {:?}",
        found.missing
    );
    // The text must not contradict the rest of the finding: reach stays weak
    // and its summary still calls the link uncertain.
    assert_eq!(found.reach_state, "weak", "reach stays weak");
    assert!(
        found
            .reach_summary
            .contains("heuristic Python test link(s)")
            && found.reach_summary.contains("relation is uncertain"),
        "reach summary: {}",
        found.reach_summary
    );
    assert_eq!(
        found.relations,
        vec![
            "related_test_relation: helper_owner_call (test_invalid_entities_do_not_cancel_neighbors)"
                .to_string()
        ]
    );
    Ok(())
}

#[test]
fn a_chain_test_beside_a_name_proximity_link_keeps_the_heuristic_text() -> Result<(), String> {
    let root = workspace("mixed", "tests/test_slug.py", SAME_STEM_TEST)?;
    fs::write(root.join("tests/test_decode.py"), VALUE_HELPER_TEST)
        .map_err(|error| format!("write value-helper test: {error}"))?;
    let found = finding(&root)?;
    let joined = found.missing.join("\n");
    assert!(
        joined.contains("Only heuristic Python test links were found for `_ref`"),
        "a name-proximity link keeps the heuristic wording: {:?}",
        found.missing
    );
    assert!(
        !joined.contains("only through helper calls"),
        "the helper-chain text applies only when every related test is a chain row: {:?}",
        found.missing
    );
    assert!(
        found
            .relations
            .iter()
            .any(|line| line.contains("related_test_relation: helper_owner_call")),
        "the helper-chain row is present: {:?}",
        found.relations
    );
    assert!(
        found
            .relations
            .iter()
            .any(|line| !line.contains("helper_owner_call")),
        "a non-chain row is present: {:?}",
        found.relations
    );
    Ok(())
}

#[test]
fn a_direct_call_does_not_get_the_helper_chain_limitation() -> Result<(), String> {
    let root = workspace("direct", "tests/test_decode.py", DIRECT_TEST)?;
    let found = finding(&root)?;
    let joined = found.missing.join("\n");
    assert!(
        !joined.contains("only through helper calls") && !joined.contains("Only heuristic"),
        "a test that calls the owner directly reaches it without a helper chain: {:?}",
        found.missing
    );
    assert!(
        found
            .relations
            .iter()
            .any(|line| line.contains("related_test_relation: syntactic_call")),
        "the direct call is a syntactic-call row: {:?}",
        found.relations
    );
    Ok(())
}

#[test]
fn a_test_with_no_call_chain_claims_no_helper_reach() -> Result<(), String> {
    let root = workspace("name-only", "tests/test_slug.py", NO_CALL_TEST)?;
    let found = finding(&root)?;
    let joined = found.missing.join("\n");
    assert!(
        !joined.contains("only through helper calls"),
        "no call chain exists, so none may be claimed: {:?}",
        found.missing
    );
    assert!(
        joined.contains("found no Python test that references `_ref(`"),
        "the existing no-reference wording is unchanged: {:?}",
        found.missing
    );
    Ok(())
}
