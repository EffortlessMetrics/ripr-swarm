//! A variable of the changed function is private to it (#22963): the same
//! word in a test's data must not credit `changed_sink_token`.

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use crate::domain::ExposureClass;
use std::path::Path;

const LOOP_OWNER: &str = "class Seq:\n    def __init__(self, steps):\n        self.steps = steps\n\n    def stream(self, value):\n        out = []\n        for idx, step in enumerate(self.steps):\n            if idx != 0:\n                out.append(value)\n        return out\n";
const ASSIGNED_OWNER: &str = "class Seq:\n    def __init__(self, steps):\n        self.steps = steps\n\n    def stream(self, value):\n        idx = len(self.steps)\n        out = []\n        if idx != 0:\n            out.append(value)\n        return out\n";

/// The finding for `idx == 0` changed to `idx != 0` in `owner`.
fn classify_idx_edit(owner: &str, test_source: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("pkg/seq.py"), owner);
    let tests = extract_tests(Path::new("tests/test_seq.py"), test_source);
    let (at, new_line) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("idx != 0"))
        .ok_or("the owner has no changed line")?;
    classify::classify_change_with_context(
        Path::new("pkg/seq.py"),
        at + 1,
        new_line,
        Some(&new_line.replace("!=", "==")),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_word_of_the_test_data_does_not_read_an_owner_local() -> Result<(), String> {
    for owner in [LOOP_OWNER, ASSIGNED_OWNER] {
        for body in [
            // `Builder().compile()` is another class with its own `stream`.
            "    app = Builder().compile()\n    assert app.stream({\"idx\": 0}) == [{\"idx\": 0}]\n",
            "    app = Builder().compile()\n    assert app.stream(dict(idx=0)) == [{\"a\": 0}]\n",
            "    app = Builder().compile()\n    idx = 0\n    assert app.stream(idx) == [0]\n",
        ] {
            let test = format!("from pkg.graph import Builder\n\n\ndef test_graph():\n{body}");
            let finding = classify_idx_edit(owner, &test)?;
            assert_eq!(
                finding.related_tests.len(),
                1,
                "the test is related by its `.stream(` call: {body}"
            );
            assert_ne!(
                finding.oracle_alignment.as_deref(),
                Some("changed_sink_token"),
                "{body}"
            );
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        }
    }
    Ok(())
}

#[test]
fn an_assertion_on_the_owners_own_result_keeps_its_credit() -> Result<(), String> {
    for owner in [LOOP_OWNER, ASSIGNED_OWNER] {
        for call in [
            "Seq([1]).stream(1) == [1]",
            "Seq([1]).stream({\"idx\": 0}) == [{\"idx\": 0}]",
        ] {
            let test = format!("from pkg.seq import Seq\n\n\ndef test_seq():\n    assert {call}\n");
            let finding = classify_idx_edit(owner, &test)?;
            assert_eq!(finding.class, ExposureClass::Exposed, "{call}");
            assert_eq!(
                finding.oracle_alignment.as_deref(),
                Some("direct"),
                "{call}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_error_assertion_still_reads_the_guarded_raise() -> Result<(), String> {
    let owner = "def check(steps):\n    idx = len(steps)\n    if idx != 0:\n        raise ValueError(\"idx must be 0\")\n    return idx\n";
    let test = "import pytest\nfrom pkg.seq import check\n\n\ndef test_check():\n    with pytest.raises(ValueError, match=\"idx must be 0\"):\n        check([1])\n";
    let finding = classify_idx_edit(owner, test)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
