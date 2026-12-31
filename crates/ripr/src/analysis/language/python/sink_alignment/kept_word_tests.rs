//! A word that a changed condition kept credits a method only from a test
//! with a tie to its class (#22966).

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use crate::domain::ExposureClass;
use std::path::Path;

const OWNER: &str = "class Seq:\n    def __init__(self, mode):\n        self.mode = mode\n\n    def stream(self, value):\n        if self.mode != 0:\n            return [value]\n        return []\n";

/// The finding for `self.mode == 0` changed to `self.mode != 0`.
fn classify_mode_edit(test_source: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new("pkg/seq.py"), OWNER);
    let tests = extract_tests(Path::new("tests/test_seq.py"), test_source);
    classify::classify_change_with_context(
        Path::new("pkg/seq.py"),
        6,
        "        if self.mode != 0:",
        Some("        if self.mode == 0:"),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_test_of_another_class_is_not_credited_for_a_shared_word() -> Result<(), String> {
    for body in [
        "    app = Graph()\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n",
        "    app = Builder().compile()\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n",
        "    app = Graph()\n    out = app.stream({\"mode\": 0})\n    assert out == [{\"mode\": 0}]\n",
        "    app = Graph()\n    app.stream(1)\n    assert app.config.mode == 0\n",
    ] {
        let test = format!("from pkg.graph import Builder, Graph\n\n\ndef test_graph():\n{body}");
        let finding = classify_mode_edit(&test)?;
        assert_eq!(finding.related_tests.len(), 1, "{body}");
        assert_ne!(
            finding.oracle_alignment.as_deref(),
            Some("changed_sink_token"),
            "{body}"
        );
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_test_with_a_tie_to_the_class_keeps_its_credit() -> Result<(), String> {
    for (import, body) in [
        (
            "from pkg.seq import Seq",
            "    assert Seq(0).stream(1) == [1]\n",
        ),
        (
            "from pkg.seq import Seq",
            "    seq = Seq(0)\n    assert seq.stream(1) == [1]\n",
        ),
        // `make` may build the class: its module is the owner's.
        (
            "from pkg.seq import make",
            "    seq = make(mode=0)\n    assert seq.stream({\"mode\": 0}) == [{\"mode\": 0}]\n",
        ),
    ] {
        let finding = classify_mode_edit(&format!("{import}\n\n\ndef test_seq():\n{body}"))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

/// The module of the class is imported for another test of the file (#23007).
#[test]
fn an_import_that_the_test_does_not_use_is_no_tie() -> Result<(), String> {
    let graph = "    app = Graph()\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n";
    let row = "@pytest.mark.parametrize(\"mode\", [0])\ndef test_graph(mode):\n    app = Graph()\n    assert app.stream({\"mode\": mode}) == [{\"mode\": 0}]\n";
    let plain = format!("def test_graph():\n{graph}");
    let helper = "def test_graph():\n    app = build()\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n";
    let handed = "def test_graph(app):\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n";
    let module = "def test_graph():\n    app = seq.make(mode=0)\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n";
    let table = "@pytest.mark.parametrize(\"app\", [make()])\ndef test_graph(app):\n    assert app.stream({\"mode\": 0}) == [{\"mode\": 0}]\n";
    for (import, test, credited) in [
        ("import pkg.seq", plain.as_str(), false),
        ("from pkg import seq", plain.as_str(), false),
        ("from pkg.seq import make", plain.as_str(), false),
        ("from pkg.seq import Seq", plain.as_str(), false),
        ("from pkg.seq import Seq", row, false),
        // Named by the test, or a name this file may have made with it.
        ("from pkg import seq", module, true),
        ("from pkg.seq import make", helper, true),
        ("from pkg.seq import make", handed, true),
        ("from pkg.seq import make", table, true),
    ] {
        let source = format!("import pytest\n{import}\nfrom pkg.graph import Graph\n\n\n{test}");
        let finding = classify_mode_edit(&source)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            credited,
            "{import}: {test}"
        );
    }
    Ok(())
}
