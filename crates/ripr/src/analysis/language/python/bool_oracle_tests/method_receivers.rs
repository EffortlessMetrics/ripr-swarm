//! A bare boolean assertion on a method of a provably constructed receiver
//! (#18687), and the receivers that must stay smoke.

use super::*;

const PATH_OWNER: &str = "class P:\n    def __init__(self, at):\n        self.at = at\n\n    def is_dir(self):\n        return not self.at or self.at.endswith(\"/\")\n\n    def name(self):\n        return self.at\n";

fn tests_in(body: &[&str]) -> String {
    let lines: String = body.iter().map(|line| format!("    {line}\n")).collect();
    format!("from src.rules import P\n\n\ndef test_dir():\n{lines}")
}

fn tests_with_params(params: &str, body: &[&str]) -> String {
    let lines: String = body.iter().map(|line| format!("    {line}\n")).collect();
    format!("from src.rules import P\n\n\ndef test_dir({params}):\n{lines}")
}

#[test]
fn given_an_inline_constructor_receiver_then_bare_and_negated_asserts_are_exact_pins() {
    let source = tests_in(&["assert P(\"\").is_dir()", "assert not P(\"a\").is_dir()"]);
    let owners = extract_owners(Path::new(RULES), PATH_OWNER);
    let mut tests = extract_tests(Path::new(TESTS_PATH), &source);
    assert_eq!(tests[0].assertions.len(), 2);
    credit(&mut tests, &owners, PATH_OWNER, &source);

    let gates: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| assertion.gate_text.as_str())
        .collect();
    assert_eq!(
        gates,
        vec![
            "assert P(\"\").is_dir() == True",
            "assert P(\"a\").is_dir() == False"
        ]
    );
    assert!(
        tests[0]
            .assertions
            .iter()
            .all(|assertion| assertion.oracle_strength == OracleStrength::Strong)
    );
}

#[test]
fn given_a_local_bound_once_to_a_constructor_then_the_assert_is_an_exact_pin() {
    for body in [
        vec!["p = P(\"\")", "assert p.is_dir()"],
        vec!["p = P(\"\")", "assert not p.is_dir()"],
        vec!["p = P(\"x\")", "if True:", "    assert not p.is_dir()"],
    ] {
        let strengths = credited_strengths(PATH_OWNER, &tests_in(&body));
        assert_eq!(strengths, vec![OracleStrength::Strong], "{body:?}");
    }
}

#[test]
fn given_a_receiver_that_is_not_provably_the_class_then_the_assert_stays_smoke() {
    for (params, body) in [
        // A fixture or parameter may be any type (pathlib's `tmp_path`).
        ("tmp_path", vec!["assert tmp_path.is_dir()"]),
        ("p", vec!["assert p.is_dir()"]),
        ("", vec!["assert self.is_dir()"]),
        ("", vec!["assert P.make(\"\").is_dir()"]),
        ("", vec!["assert make_p(\"\").is_dir()"]),
        ("", vec!["assert pkg.P(\"\").is_dir()"]),
        // Rebound, looped, walrus, deleted or augmented locals.
        ("", vec!["p = P(\"\")", "p = P(\"a\")", "assert p.is_dir()"]),
        ("", vec!["p = make_p()", "assert p.is_dir()"]),
        ("", vec!["assert p.is_dir()", "p = P(\"\")"]),
        ("", vec!["for p in [P(\"\")]:", "    assert p.is_dir()"]),
        ("", vec!["p = P(\"\")", "del p", "assert p.is_dir()"]),
        ("", vec!["p = P(\"\")", "p += 1", "assert p.is_dir()"]),
        ("", vec!["(p := P(\"\"))", "assert p.is_dir()"]),
        (
            "",
            vec!["p = P(\"\")", "p.__class__ = Other", "assert p.is_dir()"],
        ),
        ("p", vec!["p = P(\"\")", "assert p.is_dir()"]),
        (
            "",
            vec![
                "p = P(\"\")",
                "def inner():",
                "    p = P(\"a\")",
                "assert p.is_dir()",
            ],
        ),
    ] {
        let source = tests_with_params(params, &body);
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
}

#[test]
fn given_a_method_without_a_provable_bool_return_then_the_assert_stays_smoke() {
    let source = tests_in(&["assert P(\"a\").name()", "assert not P(\"\").name()"]);
    assert_eq!(
        credited_strengths(PATH_OWNER, &source),
        vec![OracleStrength::Smoke; 2]
    );
    for method in [
        "    @property\n    def is_dir(self):\n        return not self.at\n",
        "    @staticmethod\n    def is_dir(at):\n        return not at\n",
        "    async def is_dir(self):\n        return not self.at\n",
        "    def is_dir(self):\n        yield not self.at\n",
        "    def is_dir(self, *rest):\n        return not self.at\n",
        "    def is_dir(self):\n        return self.at and self.at.endswith(\"/\")\n",
        "    def is_dir(self):\n        return self.helper().endswith(\"/\")\n",
        "    def is_dir(self):\n        return not self.at\n\n    is_dir = None\n",
        "    def is_dir(self):\n        return not self.at\n\n    def is_dir(self):\n        return 1\n",
    ] {
        let owner = format!("class P:\n{method}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
}

#[test]
fn given_a_provable_bool_method_form_then_the_assert_is_an_exact_pin() {
    for method in [
        "    def is_dir(self) -> bool:\n        return self.lookup()\n",
        "    def is_dir(self):\n        return self.at == \"\"\n",
        "    def is_dir(self):\n        return self.at.startswith(\"/\") and self.at.isalpha()\n",
        "    def is_dir(self):\n        return isinstance(self.at, str)\n",
        "    def is_dir(self):\n        \"\"\"Doc.\"\"\"\n        return True\n",
    ] {
        let owner = format!("class P:\n{method}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Strong], "{owner}");
    }
}

#[test]
fn given_a_rebound_builtin_predicate_then_the_assert_stays_smoke() {
    let owner = "def isinstance(a, b):\n    return a\n\n\nclass P:\n    def is_dir(self):\n        return isinstance(self.at, str)\n";
    let strengths = credited_strengths(owner, &tests_in(&["assert P(\"\").is_dir()"]));
    assert_eq!(strengths, vec![OracleStrength::Smoke]);
}

#[test]
fn given_an_ambiguous_or_foreign_class_then_the_assert_stays_smoke() {
    // Two classes define the method, only one is imported: the import decides.
    let two = format!("{PATH_OWNER}\n\nclass Q:\n    def is_dir(self):\n        return self.at\n");
    assert_eq!(
        credited_strengths(&two, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Strong]
    );
    let source = "from src.rules import Q\n\n\ndef test_dir():\n    assert Q(\"\").is_dir()\n";
    assert_eq!(
        credited_strengths(&two, source),
        vec![OracleStrength::Smoke]
    );
    // A class twice defined in the module, a class import from elsewhere, a
    // decorated class or a construction hook.
    for owner in [
        format!("{PATH_OWNER}\n\nclass P:\n    pass\n"),
        format!("@wrap\n{PATH_OWNER}"),
        format!("{PATH_OWNER}\n    def __new__(cls, at):\n        return other\n"),
    ] {
        assert_eq!(
            credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
            vec![OracleStrength::Smoke],
            "{owner}"
        );
    }
    let foreign = "from elsewhere import P\n\n\ndef test_dir():\n    assert P(\"\").is_dir()\n";
    assert_eq!(
        credited_strengths(PATH_OWNER, foreign),
        vec![OracleStrength::Smoke]
    );
}

#[test]
fn given_a_test_that_patches_the_class_or_method_then_the_assert_stays_smoke() {
    for prelude in [
        "from unittest import mock\n\n\n@mock.patch.object(P, \"is_dir\", return_value=False)\n",
        "import pytest\n\n\n@pytest.fixture\ndef patched(monkeypatch):\n    monkeypatch.setattr(P, \"is_dir\", lambda self: False)\n\n\n",
        "P.is_dir = lambda self: False\n\n\n",
    ] {
        let source = format!(
            "from src.rules import P\n{prelude}def test_dir():\n    assert P(\"\").is_dir()\n"
        );
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
}

#[test]
fn given_a_credited_method_assert_then_the_changed_return_is_exposed() -> Result<(), String> {
    let source = tests_in(&["assert P(\"\").is_dir()"]);
    let owners = extract_owners(Path::new(RULES), PATH_OWNER);
    let mut tests = extract_tests(Path::new(TESTS_PATH), &source);
    credit(&mut tests, &owners, PATH_OWNER, &source);
    let finding = classify_change(
        Path::new(RULES),
        6,
        "        return self.at.endswith(\"/\")",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed method".to_string())?;

    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
