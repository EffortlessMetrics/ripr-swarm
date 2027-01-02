#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Discriminator narration must follow the final classification, not oracle rank.

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::TestLookup;
use super::classify_change_with_old;
use super::classify_change_with_source;
use crate::domain::{
    ExposureClass, Finding, OracleKind, OracleStrength, ProbeFamily, StageState, StaticLimitKind,
};
use std::path::Path;

// #12948: both ranges are empty for zero, so the exact output pin cannot
// distinguish the edit. Three enters the loop and distinguishes 6 from 3.
#[test]
fn changed_range_requires_a_differing_iteration_sequence() -> Result<(), String> {
    let before = "    for i in range(1, n + 1):";
    let after = "    for i in range(1, n):";
    let source =
        format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n");
    for (argument, expected, exposed) in [(0, 0, false), (-1, 0, false), (3, 6, true)] {
        let tests = format!(
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to({argument}) == {expected}\n"
        );
        let file = Path::new("src/subject.py");
        let owners = extract_owners(file, &source);
        let tests = extract_tests(Path::new("tests/test_subject.py"), &tests);
        assert_eq!(tests.len(), 1);
        let finding = super::classify_change_with_context(
            file,
            3,
            after,
            Some(before),
            &owners,
            &tests,
            super::PythonNoBehaviorContext {
                sole_line_replacement: true,
                ..Default::default()
            },
            Some(&source),
        )
        .ok_or("range edit must produce a finding")?;
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "input {argument}: {finding:?}"
        );
        if !exposed {
            assert_ne!(finding.ripr.infect.state, StageState::Yes);
        }
    }
    Ok(())
}

// #7312: independently authored from CPython ebf955df7a89ed0c7968f79faec1de49f61ed7cb
// Lib/unittest/case.py::assertListEqual and test_unittest/test_case.py::testEquality.
#[test]
fn unittest_list_equal_observes_whole_return_including_short_elements() -> Result<(), String> {
    for (before, after, expected) in [
        ("    return [1, 1]", "    return [1, 2]", "[1, 2]"),
        (
            "    return [0, 'pending']",
            "    return [0, 'ready']",
            "[0, 'ready']",
        ),
    ] {
        let source = format!("def labels():\n{after}\n");
        let tests = format!(
            "import unittest\nfrom src.subject import labels\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual(labels(), {expected})\n"
        );
        let extracted = extract_tests(Path::new("tests/test_subject.py"), &tests);
        assert_eq!(extracted.len(), 1);
        let finding = classify_case(&source, &tests, 2, before, after)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{expected}");
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Strong
        );
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    }
    Ok(())
}

#[test]
fn unittest_list_equal_preserves_ast_call_identity() -> Result<(), String> {
    for (imports, call) in [
        ("from src.subject import labels", "labels ()"),
        ("from src.subject import labels", "labels\t()"),
        ("from src.subject import labels", "(labels) ()"),
        ("from src.subject import labels as values", "(values) ()"),
        ("import src.subject as subject", "subject . labels ()"),
        ("import src.subject as subject", "(subject . labels) ()"),
        ("from src import subject", "(subject . labels) ()"),
    ] {
        let tests = format!(
            "import unittest\n{imports}\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual({call}, [1, 2])\n"
        );
        let finding = classify_case(
            "def labels():\n    return [1, 2]\n",
            &tests,
            2,
            "    return [1, 1]",
            "    return [1, 2]",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
        assert_eq!(finding.related_tests.len(), 1, "{tests}");
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Strong,
            "{tests}"
        );
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    }
    for (imports, call) in [
        ("from other import labels", "labels ()"),
        (
            "from src.subject import labels\nlabels = other",
            "labels ()",
        ),
        (
            "import src.subject as subject\nsubject = other",
            "subject . labels ()",
        ),
        (
            "import src.subject as subject\nsubject.labels = other",
            "subject . labels ()",
        ),
        ("from src.subject import labels", "labels () ()"),
        (
            "from src.subject import labels",
            "labels () . fixed_list ()",
        ),
        ("from src.subject import labels", "[labels][0] ()"),
    ] {
        let tests = format!(
            "import unittest\n{imports}\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual({call}, [1, 2])\n"
        );
        let finding = classify_case(
            "def labels():\n    return [1, 2]\n",
            &tests,
            2,
            "    return [1, 1]",
            "    return [1, 2]",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tests}");
        assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    }
    Ok(())
}

/// #18735: method-result locals credit a changed list index only when the
/// assertion subscripts that index.
#[test]
fn method_result_local_list_index_subscript_observes_changed_index() -> Result<(), String> {
    let source = "class View:\n    def pairs(self):\n        return [10, 7]\n";
    let exposed = "from src.subject import View\n\n\ndef test_pairs():\n    response = View().pairs()\n    assert response[0] == 10\n";
    let finding = classify_case_with_source(
        source,
        exposed,
        3,
        "        return [20, 7]",
        "        return [10, 7]",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let weak = "from src.subject import View\n\n\ndef test_pairs():\n    response = View().pairs()\n    assert response[1] == 7\n";
    let finding = classify_case_with_source(
        source,
        weak,
        3,
        "        return [20, 7]",
        "        return [10, 7]",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #18735 review: a list the method changes or wraps before it returns moves
/// its elements, so index 0 of the result is not element 0 of the changed
/// line. Each assertion passes before and after the edit.
#[test]
fn method_result_local_moved_list_index_is_not_the_changed_element() -> Result<(), String> {
    for (after, assertion) in [
        ("        out.reverse()\n        return out\n", "r[0] == 7"),
        ("        out.sort()\n        return out\n", "r[0] == 7"),
        ("        return sorted(out)\n", "r[0] == 7"),
        (
            "        out.insert(0, 1)\n        return out\n",
            "r[0] == 1",
        ),
        ("        out.pop(0)\n        return out\n", "r[0] == 7"),
        ("        del out[0]\n        return out\n", "r[0] == 7"),
        ("        return out[1:]\n", "r[0] == 7"),
        ("        return out[::-1]\n", "r[0] == 7"),
        ("        return [1] + out\n", "r[0] == 1"),
        ("        return [1, out]\n", "r[0] == 1"),
        ("        return [out[1], out[0]]\n", "r[0] == 7"),
        ("        out = [1, 2]\n        return out\n", "r[0] == 1"),
        (
            "        if xs:\n            out = [1, 2]\n        return out\n",
            "r[0] == 1",
        ),
        ("        out[0] = 1\n        return out\n", "r[0] == 1"),
        (
            "        if not xs:\n            return out\n        out.reverse()\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        if not xs:\n            return out\n        return [1, 2]\n",
            "r[0] == 1",
        ),
        (
            "        if xs == 0:\n            return out\n        return list(reversed(out))\n",
            "r[0] == 7",
        ),
        (
            "        def g(): return out\n        g().reverse()\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        try:\n            return out\n        finally:\n            out.reverse()\n",
            "r[0] == 7",
        ),
        (
            "        if xs: out[0] = 5\n        return out\n",
            "r[0] == 5",
        ),
        ("        out[-2] = 5\n        return out\n", "r[0] == 5"),
        (
            "        note = f\"{out.reverse()}\"\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        note = f\"{out.__setitem__(0, 1)}\"\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        def cb(): f\"{out.reverse()}\"\n        cb()\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        cb = lambda: f\"{out.reverse()}\"\n        cb()\n        return out\n",
            "r[0] == 7",
        ),
        (
            "        note = f\"{len(out)}\"\n        return out\n",
            "r[0] == 7",
        ),
    ] {
        let source =
            format!("class View:\n    def pairs(self, xs):\n        out = [10, 7]\n{after}");
        let tests = format!(
            "from src.subject import View\n\n\ndef test_pairs():\n    r = View().pairs([1])\n    assert {assertion}\n"
        );
        let finding = classify_case_with_source(
            &source,
            &tests,
            3,
            "        out = [20, 7]",
            "        out = [10, 7]",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{after}");
    }
    let finding = classify_case_with_source(
        "class View:\n    def pairs(self, xs):\n        out = [10, 7]\n        return out\n",
        "from src.subject import View\n\n\ndef test_pairs():\n    r = View().pairs([1])\n    assert r[0] == 10\n",
        3,
        "        out = [20, 7]",
        "        out = [10, 7]",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #18735 review: try/else return with a `finally` return must not index-credit.
#[test]
fn method_result_local_list_index_try_else_finally_withholds() -> Result<(), String> {
    let source = "class View:\n    def pairs(self, xs):\n        try:\n            pass\n        except ValueError:\n            pass\n        else:\n            return [10, 7]\n        finally:\n            return [1, 7]\n";
    let test = "from src.subject import View\n\n\ndef test_pairs():\n    r = View().pairs([1, 2, 3])\n    assert r[0] == 1\n";
    let finding = classify_case_with_source(
        source,
        test,
        8,
        "            return [20, 7]",
        "            return [10, 7]",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// #18735: list-index credit does not survive mutating uses before `return name`.
#[test]
fn method_result_local_list_index_withholds_after_mutation() -> Result<(), String> {
    let source = "class View:\n    def pairs(self):\n        out = [10, 7]\n        out.reverse()\n        return out\n";
    let test = "from src.subject import View\n\n\ndef test_pairs():\n    response = View().pairs()\n    assert response[0] == 7\n";
    let finding = classify_case_with_source(
        source,
        test,
        3,
        "        out = [20, 7]",
        "        out = [10, 7]",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    let comprehension =
        "class View:\n    def squares(self, xs):\n        return [x * x for x in xs]\n";
    let comp_test = "from src.subject import View\n\n\ndef test_squares():\n    r = View().squares([2])\n    assert r[0] == 4\n";
    let finding = classify_case_with_source(
        comprehension,
        comp_test,
        3,
        "        return [x * x * x for x in xs]",
        "        return [x * x for x in xs]",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn unittest_list_equal_withholds_unresolved_or_nonobserving_calls() -> Result<(), String> {
    let before = "    return [10, 21]";
    let after = "    return [10, 22]";
    for (declaration, members, body) in [
        ("class Checks(unittest.TestCase):", "", "labels()"),
        (
            "class Checks(unittest.TestCase):",
            "",
            "labels()\n        self.assertListEqual([10, 22], [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(ignore(labels()), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(labels(ignore()), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(labels(value=ignore()), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "fake.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self().assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(fake.TestCase):",
            "",
            "self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class TestChecks:",
            "",
            "self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "    def assertListEqual(self, *args):\n        pass\n",
            "self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "    def assertSequenceEqual(self, *args):\n        pass\n",
            "self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "    def fail(self, *args):\n        pass\n",
            "self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self = fake\n        self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual = ignore\n        self.assertListEqual(labels(), [10, 22])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(labels(), labels())",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(labels()[:1], [10])",
        ),
        (
            "class Checks(unittest.TestCase):",
            "",
            "self.assertListEqual(labels(), [10, 22], msg='unsupported message form')",
        ),
        (
            "class Checks(unittest.TestCase):",
            "    @unittest.skip('disabled')\n",
            "self.assertListEqual(labels(), [10, 22])",
        ),
    ] {
        let tests = format!(
            "import unittest\nimport fake\nfrom src.subject import labels, ignore\n{declaration}\n{members}    def test_labels(self):\n        {body}\n"
        );
        let extracted = extract_tests(Path::new("tests/test_subject.py"), &tests);
        assert_eq!(extracted.len(), 1, "{tests}");
        let finding = classify_case(
            "def labels():\n    return [10, 22]\n",
            &tests,
            2,
            before,
            after,
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tests}");
        assert_ne!(
            finding.ripr.reveal.discriminate.state,
            StageState::Yes,
            "{tests}"
        );
    }
    Ok(())
}

#[test]
fn unittest_list_equal_withholds_module_binding_and_framework_writes() -> Result<(), String> {
    for mutation in [
        "unittest = fake",
        "unittest.TestCase = fake.TestCase",
        "unittest.TestCase.assertListEqual = ignore",
        "unittest.TestCase.assertSequenceEqual = ignore",
        "unittest.TestCase.fail = ignore",
        "labels = ignore",
        "setattr(unittest.TestCase, 'assertListEqual', ignore)",
    ] {
        let tests = format!(
            "import unittest\nimport fake\nfrom src.subject import labels, ignore\n{mutation}\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual(labels(), [1, 2])\n"
        );
        assert_eq!(
            extract_tests(Path::new("tests/test_subject.py"), &tests).len(),
            1
        );
        let finding = classify_case(
            "def labels():\n    return [1, 2]\n",
            &tests,
            2,
            "    return [1, 1]",
            "    return [1, 2]",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{mutation}");
        assert_ne!(
            finding.ripr.reveal.discriminate.state,
            StageState::Yes,
            "{mutation}"
        );
    }
    Ok(())
}

#[test]
fn unittest_list_equal_withholds_nested_unittest_registration() -> Result<(), String> {
    let tests = "import unittest\nfrom src.subject import labels\nclass Outer(unittest.TestCase):\n    class Inner(unittest.TestCase):\n        def test_labels(self):\n            self.assertListEqual(labels(), [1, 2])\n";
    assert_eq!(
        extract_tests(Path::new("tests/test_subject.py"), tests).len(),
        1
    );
    let finding = classify_case(
        "def labels():\n    return [1, 2]\n",
        tests,
        2,
        "    return [1, 1]",
        "    return [1, 2]",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    Ok(())
}

#[test]
fn unittest_list_equal_keeps_duplicate_method_declarations_distinct() -> Result<(), String> {
    let source = "def alpha():\n    return [3, 4]\n\ndef beta():\n    return [1, 2]\n";
    for (first, second) in [("alpha", "beta"), ("beta", "alpha")] {
        let expected = |name| if name == "alpha" { "[3, 4]" } else { "[1, 2]" };
        let tests = format!(
            "import unittest\nfrom src.subject import alpha, beta\nclass A(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual({first}(), {})\nclass B(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual({second}(), {})\n",
            expected(first),
            expected(second)
        );
        assert_eq!(
            extract_tests(Path::new("tests/test_subject.py"), &tests).len(),
            2
        );
        let finding = classify_case(source, &tests, 5, "    return [1, 1]", "    return [1, 2]")?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    }
    Ok(())
}

#[test]
fn unittest_list_equal_withholds_derived_owner_results() -> Result<(), String> {
    let source = "class Answer:\n    def __init__(self, flag):\n        self.flag = flag\n    def fixed_list(self):\n        return [1, 2]\n    def __call__(self):\n        return [1, 2]\n    def __getitem__(self, index):\n        return self.fixed_list\n\ndef labels():\n    return Answer(1)\n";
    for call in ["labels().fixed_list()", "labels()()", "labels()[0]()"] {
        let tests = format!(
            "import unittest\nfrom src.subject import labels\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual({call}, [1, 2])\n"
        );
        assert_eq!(
            extract_tests(Path::new("tests/test_subject.py"), &tests).len(),
            1
        );
        let finding = classify_case(
            source,
            &tests,
            12,
            "    return Answer(0)",
            "    return Answer(1)",
        )?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{call}");
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Unknown
        );
    }
    Ok(())
}

#[test]
fn unittest_list_equal_requires_changed_python_literal_value() -> Result<(), String> {
    for (before, after, expected_class, expected_discrimination) in [
        (
            "[1, 1]",
            "[1, True]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[1, False]",
            "[1, 0]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[1]",
            "[1.0]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[1_0]",
            "[10]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "['a']",
            "[\"a\"]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[1.0]",
            "[1e0]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[16]",
            "[0x10]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        (
            "[9007199254740993]",
            "[9007199254740992.0]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        // Mixed scalar types stay conservative, even when Python distinguishes them.
        (
            "[2]",
            "[True]",
            ExposureClass::WeaklyExposed,
            StageState::Weak,
        ),
        ("[1, 1]", "[1, 2]", ExposureClass::Exposed, StageState::Yes),
        ("[False]", "[True]", ExposureClass::Exposed, StageState::Yes),
        ("[1.0]", "[2.0]", ExposureClass::Exposed, StageState::Yes),
        ("[1]", "[]", ExposureClass::Exposed, StageState::Yes),
        ("[]", "[1]", ExposureClass::Exposed, StageState::Yes),
    ] {
        let tests = format!(
            "import unittest\nfrom src.subject import labels\nclass Checks(unittest.TestCase):\n    def test_labels(self):\n        self.assertListEqual(labels(), {after})\n"
        );
        assert_eq!(
            extract_tests(Path::new("tests/test_subject.py"), &tests).len(),
            1
        );
        let finding = classify_case(
            &format!("def labels():\n    return {after}\n"),
            &tests,
            2,
            &format!("    return {before}"),
            &format!("    return {after}"),
        )?;
        assert_eq!(finding.class, expected_class, "{before} -> {after}");
        if expected_class == ExposureClass::WeaklyExposed {
            assert!(finding.activation.missing_discriminators.is_empty());
            assert!(finding.recommended_next_step.is_none());
            assert!(
                !finding
                    .evidence
                    .iter()
                    .any(|item| item.starts_with("suggested_repair_action:"))
            );
            assert_eq!(
                finding.missing[0],
                "A strong Python list oracle reaches `labels`, but static evidence cannot establish that list equality discriminates this change. Review the old and new return values under Python equality; mixed scalar kinds and nonliteral returns remain outside this bounded evidence."
            );
        }
        assert_eq!(
            finding.ripr.reveal.discriminate.state,
            expected_discrimination
        );
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Strong
        );
    }
    Ok(())
}

/// Exercise the existing source-fact producer and final classifier together.
fn classify_case(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_old(file, line, after, Some(before), &owners, &tests)
        .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

/// [`classify_case`] with the changed file's text, as production passes it.
fn classify_case_with_source(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

#[test]
fn import_limit_describes_typed_defaults_and_calls() -> Result<(), String> {
    let annotation = classify_case(
        "import typing as t\n\nclass Markup(str):\n    def expandtabs(self, /, tabsize: t.SupportsIndex = 4):\n        return tabsize\n",
        "",
        4,
        "    def expandtabs(self, /, tabsize: t.SupportsIndex = 8):",
        "    def expandtabs(self, /, tabsize: t.SupportsIndex = 4):",
    )?;
    assert!(annotation.related_tests.is_empty());

    let call = classify_case(
        "from billing import remote_total\n\ndef total(client):\n    return remote_total(client, include_tax=True)\n",
        "from src.subject import total\n\ndef test_total():\n    assert total(None) == 12\n",
        4,
        "    return remote_total(client, include_tax=False)",
        "    return remote_total(client, include_tax=True)",
    )?;
    assert_eq!(call.related_tests.len(), 1, "{call:?}");
    assert_eq!(call.ripr.reach.state, StageState::Yes, "{call:?}");

    for finding in [annotation, call] {
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::MissingImportGraph),
            "{finding:?}"
        );
        assert!(
            finding.evidence.iter().any(|line| {
                line == "static_limit missing_import_graph: changed line uses an imported name"
            }),
            "{finding:?}"
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| { line.contains("the changed line uses an imported name.") }),
            "{finding:?}"
        );
    }
    Ok(())
}

// RIPR-SPEC-0028 / #5389: a registered test may not run, or may suppress
// the assertion failure. Its exact oracle cannot lend credit to other tests.
#[test]
fn activation_controlled_python_tests_do_not_credit_their_assertions() -> Result<(), String> {
    for decorator in [
        "unittest.skip('disabled')",
        "unittest.skipIf(True, 'disabled')",
        "unittest.skipIf(DISABLED, 'runtime condition not evaluated')",
        "unittest.skipUnless(False, 'disabled')",
        "unittest.expectedFailure",
        "pytest.mark.skip(reason='disabled')",
        "pytest.mark.skipif(True, reason='disabled')",
        "pytest.mark.skipif(DISABLED, reason='runtime condition not evaluated')",
        "pytest.mark.xfail(strict=False)",
    ] {
        let test = if decorator == "unittest.expectedFailure" {
            format!(
                "class ScoreChecks(unittest.TestCase):\n    @{decorator}\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
            )
        } else {
            format!("@{decorator}\ndef test_score():\n    assert score(0) == 8\n")
        };
        let tests =
            format!("import unittest\nimport pytest\nfrom src.subject import score\n{test}");
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        // An unconditional skip provably never runs, so the finding is a
        // gap; any control whose effect depends on a condition, `strict` or
        // the runner stays an unestablished limit (#13657 Python follow-up).
        let never_runs = matches!(
            decorator,
            "unittest.skip('disabled')" | "pytest.mark.skip(reason='disabled')"
        );
        let expected = if never_runs {
            ExposureClass::WeaklyExposed
        } else {
            ExposureClass::StaticUnknown
        };
        assert_eq!(finding.class, expected, "{decorator}");
        assert_ne!(
            finding.ripr.reveal.discriminate.state,
            StageState::Yes,
            "{decorator}"
        );
        let marker = if never_runs {
            "related_test_never_runs"
        } else {
            "test activation"
        };
        assert!(
            finding.evidence.iter().any(|line| line.contains(marker)),
            "{decorator}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

// A test that provably never runs under the default invocation is no
// evidence, so a finding it alone reaches is a gap, like an `#[ignore]`d Rust
// test. Every control whose effect depends on a condition, `strict`, the
// installed modules or an unresolved binding stays an abstention, and so does
// a finding beside one such test.
#[test]
fn a_test_that_provably_never_runs_leaves_a_gap_not_an_abstention() -> Result<(), String> {
    let body = "def test_score():\n    assert score(0) == 8\n";
    let header = "import pytest\nimport unittest\nfrom src.subject import score\n";
    let never_runs = [
        format!("{header}@pytest.mark.skip(reason='off')\n{body}"),
        format!("{header}@pytest.mark.skip\n{body}"),
        format!("{header}@unittest.skip('off')\n{body}"),
        format!("{header}pytest.skip('off', allow_module_level=True)\n{body}"),
        format!(
            "{header}@pytest.mark.parametrize('n', [])\ndef test_score(n):\n    assert score(0) == 8\n"
        ),
        format!("{header}{body}test_score = None\n"),
        // Other pytest marks keep the skip on the collected function, and
        // `unittest.skip` replaces the body itself under any outer wrapper.
        format!("{header}@pytest.mark.slow\n@pytest.mark.skip(reason='off')\n{body}"),
        format!("{header}from helpers import wrap\n@wrap\n@unittest.skip('off')\n{body}"),
    ];
    for tests in &never_runs {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert_eq!(finding.static_limit_kind, None, "{tests}");
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with("related_test_never_runs:")),
            "{tests}: {:?}",
            finding.evidence
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("never runs")),
            "{tests}: {:?}",
            finding.missing
        );
    }
    let unestablished = [
        format!("{header}@pytest.mark.skipif(DISABLED, reason='off')\n{body}"),
        format!("{header}@pytest.mark.xfail\n{body}"),
        format!("{header}@pytest.mark.xfail(reason='flaky')\n{body}"),
        format!("{header}@unittest.skipIf(DISABLED, 'off')\n{body}"),
        format!("{header}pytestmark = pytest.mark.skipif(DISABLED, reason='off')\n{body}"),
        format!("{header}np = pytest.importorskip('numpy')\n{body}"),
        format!("{header}__test__ = bool(ENABLED)\n{body}"),
        // An external base ahead of the local `False` may rebind `__test__`.
        format!(
            "{header}class Base:\n    __test__ = False\nclass TestScore(ExternalBase, Base):\n    def test_score(self):\n        assert score(0) == 8\n"
        ),
        // One provably dead test beside one whose activation is unknown.
        format!(
            "{header}@pytest.mark.skip(reason='off')\n{body}@pytest.mark.skipif(DISABLED, reason='off')\ndef test_score_again():\n    assert score(0) == 8\n"
        ),
    ];
    for tests in &unestablished {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{tests}");
    }
    // An active exact test beside a dead one still credits the edit.
    let tests = format!(
        "{header}@pytest.mark.skip(reason='off')\n{body}def test_score_live():\n    assert score(0) == 8\n"
    );
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        &tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
    Ok(())
}

#[test]
fn unittest_case_skip_requires_a_resolved_runner_binding() -> Result<(), String> {
    let cases = [
        (
            "import unittest\n@unittest.case.skip('off')",
            ExposureClass::WeaklyExposed,
        ),
        (
            "from unittest.case import skip as disabled\n@disabled('off')",
            ExposureClass::WeaklyExposed,
        ),
        (
            "if configured:\n    import unittest\n@unittest.case.skip('off')",
            ExposureClass::StaticUnknown,
        ),
        (
            "import unittest\nunittest.case.skip = custom\n@unittest.case.skip('off')",
            ExposureClass::StaticUnknown,
        ),
        (
            "import unittest\nfrom unittest import case as case_alias\ncase_alias.skip = lambda reason: (lambda fn: fn)\n@unittest.case.skip('off')",
            ExposureClass::StaticUnknown,
        ),
        (
            "import unittest\nfrom unittest import case as case_alias\n@unittest.case.skip('off')",
            ExposureClass::WeaklyExposed,
        ),
        (
            "import unittest\nfrom unittest import case as case_alias\n(case_alias.skip, marker) = (lambda reason: (lambda fn: fn), 0)\n@unittest.case.skip('off')",
            ExposureClass::StaticUnknown,
        ),
        ("", ExposureClass::Exposed),
    ];
    for (declaration, expected) in cases {
        let tests = format!(
            "from src.subject import score\n{declaration}\ndef test_score():\n    assert score(0) == 8\n"
        );
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, expected, "{declaration}");
        assert_eq!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with("related_test_never_runs:")),
            expected == ExposureClass::WeaklyExposed,
            "{declaration}"
        );
    }
    Ok(())
}

// Review of #13734: forms that look dead but still run. Each must stay an
// abstention, never a gap.
#[test]
fn a_test_that_can_still_run_is_never_reported_as_never_running() -> Result<(), String> {
    let header = "import pytest\nimport unittest\nfrom src.subject import score\n";
    let cases = [
        // `python -m unittest` ignores pytest marks and `__test__`.
        format!(
            "{header}class TestScore(unittest.TestCase):\n    __test__ = False\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
        ),
        format!(
            "{header}class TestScore(unittest.TestCase):\n    @pytest.mark.skip(reason='off')\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
        ),
        // `__test__` re-enabled at runtime.
        format!(
            "{header}class Base:\n    __test__ = False\n    def __init_subclass__(cls):\n        cls.__test__ = True\nclass TestScore(Base):\n    def test_score(self):\n        assert score(0) == 8\n"
        ),
        format!(
            "{header}def enable(cls):\n    cls.__test__ = True\n    return cls\n@enable\nclass TestScore:\n    __test__ = False\n    def test_score(self):\n        assert score(0) == 8\n"
        ),
        format!(
            "{header}class TestScore:\n    __test__ = False\n    def test_score(self):\n        assert score(0) == 8\nTestScore.__test__ = True\n"
        ),
        format!(
            "{header}class TestScore(metaclass=Meta):\n    __test__ = False\n    def test_score(self):\n        assert score(0) == 8\n"
        ),
        format!(
            "{header}__test__ = False\ndef test_score():\n    assert score(0) == 8\nglobals()['__test__'] = True\n"
        ),
        // A loop over an iterable that may be empty may bind nothing.
        format!(
            "{header}def test_score():\n    assert score(0) == 8\nfor test_score in range(0):\n    pass\n"
        ),
        // A class `__test__ = False` is the abstract-suite idiom: a subclass
        // re-enables it and runs the inherited tests.
        format!(
            "{header}class TestScore:\n    __test__ = False\n    def test_score(self):\n        assert score(0) == 8\n"
        ),
        format!(
            "{header}class TestScoreBase:\n    __test__ = False\n    def test_score(self):\n        assert score(0) == 8\nclass TestScoreReal(TestScoreBase):\n    __test__ = True\n    def test_other(self):\n        pass\n"
        ),
        // A registering decorator keeps the shadowed definition reachable.
        format!(
            "{header}CASES = []\ndef case(fn):\n    CASES.append(fn)\n    return fn\n@case\ndef test_score():\n    assert score(0) == 8\ntest_score = None\n"
        ),
        // A local base later rebound to another class is not resolved.
        format!(
            "{header}class Base:\n    pass\nBase = unittest.IsolatedAsyncioTestCase\nclass TestScore(Base):\n    @pytest.mark.skip(reason='off')\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
        ),
        // A skip name the file rebinds is not the runner's skip.
        format!(
            "{header}from unittest import skip\ndef skip(reason):\n    return lambda fn: fn\n@skip('x')\ndef test_score():\n    assert score(0) == 8\n"
        ),
        format!(
            "{header}from unittest import skip\nif True:\n    skip = lambda reason: (lambda fn: fn)\n@skip('x')\ndef test_score():\n    assert score(0) == 8\n"
        ),
        // A class/method duplicate argname under a base outside the file: the
        // collection error is pytest's; `python -m unittest` still runs it.
        format!(
            "{header}@pytest.mark.parametrize('x', [1])\nclass TestScore(AsyncBase):\n    @pytest.mark.parametrize('x', [2])\n    def test_score(self, x=None):\n        self.assertEqual(score(0), 8)\n"
        ),
        // A wrapper applied over a pytest mark may return a fresh callable
        // without the mark, which pytest collects and runs.
        format!(
            "{header}from helpers import wrap\n@wrap\n@pytest.mark.skip(reason='off')\ndef test_score():\n    assert score(0) == 8\n"
        ),
        format!(
            "{header}from helpers import wrap\n@wrap\n@pytest.mark.parametrize('x', [])\ndef test_score(x):\n    assert score(0) == 8\n"
        ),
        // A wrapper that drops the method's mark leaves only the class
        // parametrize, so the duplicate never reaches collection.
        format!(
            "{header}from helpers import wrap\n@pytest.mark.parametrize('x', [1])\nclass TestScore:\n    @wrap\n    @pytest.mark.parametrize('x', [2])\n    def test_score(self, x):\n        assert score(0) == 8\n"
        ),
        // A module skip patched through an attribute is not the runner's.
        format!(
            "{header}pytest.skip = lambda *a, **kw: None\npytest.skip('off', allow_module_level=True)\ndef test_score():\n    assert score(0) == 8\n"
        ),
        // A module-level skip through a rebound `pytest` lets the import finish.
        format!(
            "{header}from types import SimpleNamespace\npytest = SimpleNamespace(skip=lambda *a, **kw: None)\npytest.skip('off', allow_module_level=True)\ndef test_score():\n    assert score(0) == 8\n"
        ),
        // An alias taken before the rebinding is collected and runs.
        format!(
            "{header}def test_score():\n    assert score(0) == 8\ntest_score_kept = test_score\ntest_score = None\n"
        ),
        // A base this file does not define may be a unittest `TestCase`.
        format!(
            "{header}class TestScore(unittest.IsolatedAsyncioTestCase):\n    @pytest.mark.skip(reason='off')\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
        ),
        format!(
            "{header}class TestScore(ProjectBase):\n    @pytest.mark.parametrize('n', [])\n    def test_score(self, n):\n        assert score(0) == 8\n"
        ),
        // Module-site controls do not travel with a test another module
        // imports, so they never prove the test is dead.
        format!(
            "{header}pytestmark = pytest.mark.skip(reason='off')\ndef test_score():\n    assert score(0) == 8\n"
        ),
        format!(
            "{header}pytestmark = [pytest.mark.skip(reason='off')]\ndef test_score():\n    assert score(0) == 8\n"
        ),
        format!("{header}__test__ = False\ndef test_score():\n    assert score(0) == 8\n"),
    ];
    for tests in &cases {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.starts_with("related_test_never_runs:")),
            "{tests}: {:?}",
            finding.evidence
        );
    }
    // `unittest.skip` still never runs under either runner.
    let tests = format!(
        "{header}class TestScore(unittest.TestCase):\n    @unittest.skip('off')\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n"
    );
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        &tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    Ok(())
}

// A boolean-literal condition that never triggers the skip leaves the test
// running, so its exact oracle credits the edit (#9271 trap controls).
#[test]
fn an_inert_literal_skip_condition_keeps_oracle_credit() -> Result<(), String> {
    for decorator in [
        "pytest.mark.skipif(False, reason='never')",
        "pytest.mark.xfail(False, reason='never')",
        "unittest.skipIf(False, 'never')",
        "unittest.skipUnless(True, 'never')",
    ] {
        let tests = format!(
            "import unittest\nimport pytest\nfrom src.subject import score\n@{decorator}\ndef test_score():\n    assert score(0) == 8\n"
        );
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{decorator}");
    }
    Ok(())
}

#[test]
fn unittest_metadata_ignored_by_ordinary_pytest_keeps_active_oracle_credit() -> Result<(), String> {
    for test in [
        "@unittest.expectedFailure\ndef test_score():\n    assert score(0) == 8\n",
        "@unittest.skip('ignored class flag')\nclass TestScore:\n    def test_score(self):\n        assert score(0) == 8\n",
        "@unittest.skipIf(True, 'ignored class flag')\nclass TestScore:\n    def test_score(self):\n        assert score(0) == 8\n",
        "@unittest.skipUnless(False, 'ignored class flag')\nclass TestScore:\n    def test_score(self):\n        assert score(0) == 8\n",
        "@unittest.expectedFailure\nclass TestScore:\n    def test_score(self):\n        assert score(0) == 8\n",
    ] {
        let tests = format!("import unittest\nfrom src.subject import score\n{test}");
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn explicit_nonframework_imports_cannot_disable_python_oracle_credit() -> Result<(), String> {
    for declaration in [
        "import project_marks as pytest\n@ pytest.mark.skip(reason='custom')",
        "from local_marks import pytest\n@ pytest.mark.skip(reason='custom')",
        "import project_marks as unittest\n@ unittest.skip('custom')",
        "import pytest\nfrom local_marks import pytest\n@ pytest.mark.skip(reason='custom')",
    ] {
        let tests = format!(
            "from src.subject import score\n{declaration}\ndef test_score():\n    assert score(0) == 8\n"
        );
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

// Every form here is an unconditional skip, so the finding is a gap that
// names the dead test, never a credit.
#[test]
fn class_and_aliased_activation_controls_do_not_credit_python_tests() -> Result<(), String> {
    for tests in [
        "import unittest\nfrom src.subject import score\n@unittest.skip('disabled')\nclass ScoreChecks(unittest.TestCase):\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n",
        "import pytest as pt\nfrom src.subject import score\n@pt.mark.skip(reason='disabled')\nclass TestScore:\n    def test_score(self):\n        assert score(0) == 8\n",
        "from unittest import skip as disabled\nfrom src.subject import score\n@disabled('disabled')\ndef test_score():\n    assert score(0) == 8\n",
        "from pytest import mark as marks\nfrom src.subject import score\n@marks.skip(reason='disabled')\nclass Mixin:\n    def test_score(self):\n        assert score(0) == 8\nclass TestScore(Mixin):\n    pass\n",
    ] {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    }
    Ok(())
}

#[test]
fn unaliased_dotted_python_imports_use_bound_root_for_activation() -> Result<(), String> {
    for (declaration, controlled) in [
        (
            "import project_marks as unittest\nimport unittest.mock",
            true,
        ),
        (
            "import unittest.mock\nimport project_marks as unittest",
            false,
        ),
        (
            "import project_marks as unittest\nimport unittest.mock as helper",
            false,
        ),
        (
            "import unittest.mock as helper\nimport project_marks as unittest",
            false,
        ),
    ] {
        let tests = format!(
            "from src.subject import score\n{declaration}\n@unittest.skip('control')\ndef test_score():\n    assert score(0) == 8\n"
        );
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            &tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(
            finding.class,
            if controlled {
                ExposureClass::WeaklyExposed
            } else {
                ExposureClass::Exposed
            },
            "{tests}"
        );
    }
    Ok(())
}

#[test]
fn active_python_oracle_keeps_credit_beside_a_disabled_test() -> Result<(), String> {
    let tests = "import unittest\nfrom src.subject import score\n@unittest.skip('disabled')\ndef test_disabled_score():\n    assert score(0) == 8\n\ndef test_active_score():\n    assert score(0) == 8\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let disabled = finding
        .related_tests
        .iter()
        .find(|test| test.name == "test_disabled_score")
        .ok_or_else(|| "disabled test pointer must remain visible".to_string())?;
    assert_eq!(
        disabled.oracle_strength,
        crate::domain::OracleStrength::Unknown
    );
    Ok(())
}

#[test]
fn disabled_exact_python_oracle_cannot_lend_credit_to_an_active_smoke_test() -> Result<(), String> {
    let tests = "import unittest\nfrom src.subject import score\n@unittest.skip('disabled')\ndef test_disabled_score():\n    assert score(0) == 8\n\ndef test_active_score():\n    assert score(0)\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    Ok(())
}

#[test]
fn unrelated_python_decorator_names_do_not_disable_active_oracles() -> Result<(), String> {
    let tests = "from src.subject import score\n\ndef skip_notes(f):\n    return f\n\n@skip_notes\ndef test_score():\n    assert score(0) == 8\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn disabled_python_boundary_input_cannot_activate_an_active_neighbor_oracle() -> Result<(), String>
{
    let tests = "import unittest\nfrom src.subject import score\n@unittest.skip('disabled')\ndef test_disabled_score():\n    assert score(10) == 1\n\ndef test_active_score():\n    assert score(11) == 1\n";
    let finding = classify_case(
        "def score(value):\n    return 1 if value >= 10 else 0\n",
        tests,
        2,
        "    return 1 if value > 10 else 0",
        "    return 1 if value >= 10 else 0",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    Ok(())
}

/// A runner skip marker does not make the marked function uncallable.
/// Withholding its oracle must not erase potential writes before an active call.
#[test]
fn marked_python_test_body_rebinding_cannot_manufacture_an_active_boundary() -> Result<(), String> {
    let tests = "import pytest\nimport src.subject as subject\nfrom src.subject import score\n@ pytest.mark.skip(reason='runner skipped')\ndef test_marked_mutation():\n    subject.LIMIT = 5\n\ndef test_active_score():\n    test_marked_mutation()\n    assert score(10) == 1\n";
    let finding = classify_case(
        "LIMIT = 10\ndef score(value):\n    return 1 if value >= LIMIT else 0\n",
        tests,
        3,
        "    return 1 if value > LIMIT else 0",
        "    return 1 if value >= LIMIT else 0",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    Ok(())
}

/// Keep the exact non-credit wording separate from the positive control below.
#[test]
fn disabled_python_import_alias_cannot_supply_an_active_tests_observer_identity()
-> Result<(), String> {
    let tests = "import unittest\nfrom src.subject import score\n\nclass TestDisabled:\n    @unittest.skip('disabled')\n    def test_score(self):\n        from src.subject import score as observer\n        assert observer(0) == 8\n\nclass TestActive:\n    def test_score(self):\n        from other import observer\n        score(0)\n        assert observer(0) == 8\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    Ok(())
}

#[test]
fn skipped_python_base_class_controls_an_overridden_test() -> Result<(), String> {
    let tests = "import unittest\nfrom src.subject import score\n@unittest.skip('disabled')\nclass Base(unittest.TestCase):\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n\nclass Child(Base):\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    // `unittest.skip` on the base sets `__unittest_skip__`, which the
    // overriding child inherits, so neither test runs: a gap.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn python_test_body_imports_cannot_rebind_definition_scope_activation() -> Result<(), String> {
    for tests in [
        "from unittest import skip as disabled\nfrom src.subject import score\n@disabled('skip')\ndef test_score():\n    from other import disabled\n    assert score(0) == 8\n",
        "import unittest as control\nfrom src.subject import score\n@control.skip('skip')\ndef test_score():\n    import other as control\n    assert score(0) == 8\n",
        "import unittest\nfrom unittest import skip as disabled\nfrom src.subject import score\n@disabled('skip')\nclass TestScore(unittest.TestCase):\n    from other import disabled\n    def test_score(self):\n        assert score(0) == 8\n",
    ] {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    }
    // The inverse body alias must not retroactively turn a transparent
    // definition-scope decorator into a skip.
    for tests in [
        "from other import disabled\nfrom src.subject import score\n@disabled('note')\ndef test_score():\n    from unittest import skip as disabled\n    assert score(0) == 8\n",
        "from src.subject import score\nclass TestScore:\n    from unittest import skip as disabled\n    @disabled('skip')\n    def test_score(self):\n        from other import disabled\n        assert score(0) == 8\n",
    ].into_iter().enumerate() {
        let (index, tests) = tests;
        let finding = classify_case("def score(value):\n    return 8\n", tests, 2, "    return 7", "    return 8")?;
        assert_eq!(finding.class, if index == 0 { ExposureClass::Exposed } else { ExposureClass::WeaklyExposed }, "{tests}");
    }
    Ok(())
}

#[test]
fn disabled_python_mock_cannot_suppress_an_independent_active_oracle() -> Result<(), String> {
    let tests = "import unittest\nfrom unittest.mock import patch\nfrom src.subject import score\n@unittest.skip('disabled')\n@patch('src.subject.score')\ndef test_disabled_score(fake):\n    assert score(0) == 8\n\ndef test_active_score():\n    assert score(0) == 8\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn python_method_body_does_not_use_class_local_owner_imports() -> Result<(), String> {
    for tests in [
        "from other import score\nclass TestScore:\n    from src.subject import score\n    def test_score(self):\n        assert score(0) == 8\n",
        "from other import score\nclass Mixin:\n    from src.subject import score\n    def test_score(self):\n        assert score(0) == 8\nclass TestScore(Mixin):\n    pass\n",
    ] {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tests}");
    }
    let tests = "from src.subject import score\nclass TestScore:\n    from other import score\n    def test_score(self):\n        assert score(0) == 8\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn python_later_imports_cannot_rewrite_applied_activation_controls() -> Result<(), String> {
    for tests in [
        "from unittest import skip as disabled\nfrom src.subject import score\n@disabled('skip')\ndef test_score():\n    assert score(0) == 8\nfrom other import disabled\n",
        "from unittest import skip as disabled\nfrom src.subject import score\nclass TestScore:\n    @disabled('skip')\n    def test_score(self):\n        assert score(0) == 8\n    from other import disabled\n",
        "import unittest\nfrom unittest import skip as disabled\nfrom src.subject import score\n@disabled('skip')\nclass Base(unittest.TestCase):\n    pass\nfrom other import disabled\nclass Child(Base):\n    def test_score(self):\n        self.assertEqual(score(0), 8)\n",
        "from unittest import skip as disabled\nfrom src.subject import score\nclass Mixin:\n    @disabled('skip')\n    def test_score(self):\n        assert score(0) == 8\nfrom other import disabled\nclass TestScore(Mixin):\n    pass\n",
    ] {
        let finding = classify_case(
            "def score(value):\n    return 8\n",
            tests,
            2,
            "    return 7",
            "    return 8",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    }
    let tests = "from other import disabled\nfrom src.subject import score\nclass TestScore:\n    @disabled('note')\n    def test_score(self):\n        assert score(0) == 8\n    from unittest import skip as disabled\n";
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// Keep the exact non-credit wording separate from the positive control below.
fn assert_strong_oracle_is_not_discrimination(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    assert_eq!(
        finding.ripr.reveal.discriminate.summary,
        "Related Python test uses an `exact_value` oracle, but static evidence does not establish discrimination of the changed behavior."
    );
}

/// Explicit positional and keyword arguments both bypass the changed default.
#[test]
fn overridden_default_does_not_get_a_positive_discriminator_summary() -> Result<(), String> {
    let source =
        "def render(name, verbose=True):\n    return f\"[debug] {name}\" if verbose else name\n";
    for invocation in ["render(\"Sam\", verbose=False)", "render(\"Sam\", False)"] {
        let tests = format!(
            "from src.subject import render\n\ndef test_render():\n    assert {invocation} == \"Sam\"\n"
        );
        let finding = classify_case(
            source,
            &tests,
            1,
            "def render(name, verbose=False):",
            "def render(name, verbose=True):",
        )?;
        assert_strong_oracle_is_not_discrimination(&finding);
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|missing| missing.value == "call `render` without `verbose`"),
            "the existing omission repair must survive the narration fix"
        );
    }
    Ok(())
}

/// Omitting the parameter reaches the changed default under an exact observer.
#[test]
fn exercised_default_retains_its_positive_discriminator_summary() -> Result<(), String> {
    let finding = classify_case(
        "def render(name, verbose=True):\n    return f\"[debug] {name}\" if verbose else name\n",
        "from src.subject import render\n\ndef test_render():\n    assert render(\"Sam\") == \"[debug] Sam\"\n",
        1,
        "def render(name, verbose=False):",
        "def render(name, verbose=True):",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    assert_eq!(
        finding.ripr.reveal.discriminate.summary,
        "Related Python test uses an `exact_value` oracle; static evidence suggests the changed behavior is discriminated."
    );
    Ok(())
}

/// Observing the unchanged input is not observing the changed return value.
#[test]
fn orthogonal_strong_oracle_does_not_get_a_positive_discriminator_summary() -> Result<(), String> {
    let finding = classify_case(
        "def next_value(count):\n    return count - 1\n",
        "from src.subject import next_value\n\ndef test_input():\n    count = 5\n    result = next_value(count)\n    assert count == 5\n    assert result > 0\n",
        2,
        "    return count + 1",
        "    return count - 1",
    )?;
    assert_strong_oracle_is_not_discrimination(&finding);
    Ok(())
}

/// An exact normal-path result does not discriminate a changed raised exception.
#[test]
fn normal_path_oracle_does_not_credit_the_changed_error_path_summary() -> Result<(), String> {
    let finding = classify_case(
        "def parse(text):\n    if not text:\n        raise KeyError(\"empty\")\n    return int(text)\n",
        "from src.subject import parse\n\ndef test_parse():\n    assert parse(\"42\") == 42\n",
        3,
        "        raise ValueError(\"empty\")",
        "        raise KeyError(\"empty\")",
    )?;
    // The exact value assertion observes another behavior family, so it is
    // not credited as a strong-but-orthogonal observer: the finding names the
    // missing exception discriminator (#5572) and the row shows the assertion
    // ungraded (#20254).
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    assert_eq!(
        finding.ripr.reveal.discriminate.summary,
        "Python preview adapter found no strong discriminator; missing proof: `raises KeyError matching \"empty\"`."
    );
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle.as_deref(),
        Some("assert parse(\"42\") == 42")
    );
    assert_eq!(
        finding.related_tests[0].miss,
        Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed)
    );
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Unknown
    );
    Ok(())
}

/// A named static limitation remains the first authority even with a strong test.
#[test]
fn static_limit_keeps_its_named_discriminator_summary() -> Result<(), String> {
    let finding = classify_case(
        "def call_named(client, name):\n    return getattr(client, name)()\n",
        "from src.subject import call_named\n\ndef test_call():\n    assert call_named(client, \"total\") == 10\n",
        2,
        "    return client.total()",
        "    return getattr(client, name)()",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
    assert_eq!(
        finding.ripr.reveal.discriminate.summary,
        "Static limit `dynamic_dispatch` prevents a safe Python discriminator claim."
    );
    Ok(())
}

/// Assert the fixture parsed into the intended owner before the verdict is read.
fn assert_owner(finding: &Finding, qualified: &str) {
    assert_eq!(
        finding.probe.owner.as_ref().map(|owner| owner.0.as_str()),
        Some(format!("python:src/subject.py::{qualified}").as_str()),
        "fixture must parse the intended owner"
    );
}

fn missing_boundary<'a>(finding: &'a Finding, value: &str) -> Option<&'a str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .find(|missing| missing.value == value)
        .map(|missing| missing.reason.as_str())
}

fn observed(finding: &Finding, value: &str) -> bool {
    finding
        .activation
        .observed_values
        .iter()
        .any(|fact| fact.value == value)
}

const INVENTORY_SOURCE: &str = "from dataclasses import dataclass\n\n\n@dataclass\nclass Item:\n    sku: str\n    on_hand: int\n\n\ndef reserve(item: Item, qty: int) -> int:\n    if qty >= item.on_hand:\n        raise ValueError(\"insufficient stock\")\n    item.on_hand -= qty\n    return item.on_hand\n";

/// The walkthrough inventory shape: `qty > item.on_hand` -> `qty >= item.on_hand`
/// with one exact assertion far from the boundary (10 on hand, reserve 3). The
/// old and new predicates agree on that input, so the exact oracle does not
/// discriminate the change and the finding must not be `exposed`.
#[test]
fn predicate_boundary_off_boundary_exact_oracle_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        INVENTORY_SOURCE,
        "import unittest\n\nfrom src.subject import Item, reserve\n\n\nclass ItemTests(unittest.TestCase):\n    def test_reserve_reduces(self):\n        item = Item(\"a\", 10)\n        self.assertEqual(reserve(item, 3), 7)\n",
        11,
        "    if qty > item.on_hand:",
        "    if qty >= item.on_hand:",
    )?;
    assert_owner(&finding, "reserve");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    // `item.on_hand` is unresolved, so the boundary is not established either
    // way: the finding is weak, the reason names the unresolved operand, and
    // no typed repair target (and so no repair card) is produced.
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "an unresolved operand must not become a typed repair target: {:?}",
        finding.activation.missing_discriminators
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("cannot bind `item.on_hand` to a test input")),
        "{:?}",
        finding.missing
    );
    assert!(observed(&finding, "qty = 3"), "{finding:?}");
    assert!(!observed(&finding, "qty == item.on_hand"));
    Ok(())
}

/// Unresolved attribute operands fail closed even when the test input happens
/// to sit on the boundary at runtime: static evidence cannot bind
/// `item.on_hand` through the `Item(...)` constructor.
#[test]
fn predicate_boundary_unresolved_attribute_operand_fails_closed() -> Result<(), String> {
    let finding = classify_case(
        INVENTORY_SOURCE,
        "from src.subject import Item, reserve\n\ndef test_reserve_all():\n    assert reserve(Item(\"a\", 3), 3) == 0\n",
        11,
        "    if qty > item.on_hand:",
        "    if qty >= item.on_hand:",
    )?;
    assert_owner(&finding, "reserve");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    // This test is on the boundary at runtime; naming the equality as missing
    // would hand out a repair card for a test that already exists.
    // The Python repair card requires a first missing discriminator, so an
    // empty list is what keeps the card off this finding.
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

const DISCOUNT_SOURCE: &str =
    "def bulk_discount(quantity):\n    if quantity >= 100:\n        return 0.15\n    return 0.0\n";

/// Positive control: an exact assertion that calls the owner exactly at the
/// literal boundary pins the changed predicate and keeps `exposed`.
#[test]
fn predicate_boundary_literal_boundary_call_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        DISCOUNT_SOURCE,
        "from src.subject import bulk_discount\n\ndef test_bulk_discount_at_threshold():\n    assert bulk_discount(100) == 0.15\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_owner(&finding, "bulk_discount");
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(observed(&finding, "quantity == 100"), "{finding:?}");
    assert!(observed(&finding, "quantity = 100"), "{finding:?}");
    Ok(())
}

/// Discriminating negative for the control above: the same exact oracle one
/// step away from the literal boundary does not pin it.
#[test]
fn predicate_boundary_literal_off_boundary_call_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        DISCOUNT_SOURCE,
        "from src.subject import bulk_discount\n\ndef test_bulk_discount_large():\n    assert bulk_discount(150) == 0.15\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_boundary(&finding, "quantity == 100"),
        Some(
            "No strong related test call places quantity equal to 100; observed quantity values: 150"
        )
    );
    assert!(!observed(&finding, "quantity == 100"));
    Ok(())
}

/// Two parameters bound to equal literals (positional and keyword forms, and
/// numeric forms Python compares equal) pin a parameter-to-parameter boundary.
#[test]
fn predicate_boundary_equal_parameter_bindings_stay_exposed() -> Result<(), String> {
    let source = "def reserve(on_hand, qty):\n    if qty >= on_hand:\n        return 0\n    return on_hand - qty\n";
    for call in [
        "reserve(3, 3)",
        "reserve(3, qty=3)",
        "reserve(qty=3, on_hand=3.0)",
    ] {
        let tests = format!(
            "from src.subject import reserve\n\ndef test_reserve_boundary():\n    assert {call} == 0\n"
        );
        let finding = classify_case(
            source,
            &tests,
            2,
            "    if qty > on_hand:",
            "    if qty >= on_hand:",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{call}: {finding:?}");
        assert!(observed(&finding, "qty == on_hand"), "{call}");
    }
    Ok(())
}

/// A literal default binds an omitted parameter; an explicit override that
/// moves off the boundary does not.
#[test]
fn predicate_boundary_uses_literal_defaults_for_omitted_parameters() -> Result<(), String> {
    let source = "def over_limit(total, limit=10):\n    if total > limit:\n        return True\n    return False\n";
    let at_default = classify_case(
        source,
        "from src.subject import over_limit\n\ndef test_at_limit():\n    assert over_limit(10) == False\n",
        2,
        "    if total >= limit:",
        "    if total > limit:",
    )?;
    assert_eq!(at_default.class, ExposureClass::Exposed, "{at_default:?}");
    let overridden = classify_case(
        source,
        "from src.subject import over_limit\n\ndef test_at_limit():\n    assert over_limit(10, limit=5) == True\n",
        2,
        "    if total >= limit:",
        "    if total > limit:",
    )?;
    assert_eq!(overridden.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        missing_boundary(&overridden, "total == limit"),
        Some(
            "No strong related test call places total equal to limit; observed total values: 10; observed limit values: 5"
        )
    );
    Ok(())
}

/// Method calls bind arguments after the implicit `self` receiver.
#[test]
fn predicate_boundary_binds_method_arguments_after_self() -> Result<(), String> {
    let source = "class Cart:\n    def is_bulk(self, count):\n        if count >= 3:\n            return True\n        return False\n";
    for (count, expected) in [
        ("3", ExposureClass::Exposed),
        ("4", ExposureClass::WeaklyExposed),
    ] {
        let tests = format!(
            "from src.subject import Cart\n\ndef test_is_bulk():\n    cart = Cart()\n    assert cart.is_bulk({count}) == True\n"
        );
        let finding = classify_case(
            source,
            &tests,
            3,
            "        if count > 3:",
            "        if count >= 3:",
        )?;
        assert_owner(&finding, "Cart.is_bulk");
        assert_eq!(finding.class, expected, "count={count}: {finding:?}");
    }
    Ok(())
}

/// A computed operand cannot be bound to a test input: with literal owner
/// inputs visible it fails closed without inventing a typed discriminator.
/// A non-relational predicate is outside the boundary rule and keeps the
/// existing strong-oracle verdict.
#[test]
fn predicate_boundary_scope_computed_and_non_relational_predicates() -> Result<(), String> {
    let computed = classify_case(
        "def is_long(name):\n    if len(name) > 3:\n        return True\n    return False\n",
        "from src.subject import is_long\n\ndef test_is_long():\n    assert is_long(\"abcd\") == True\n",
        2,
        "    if len(name) >= 3:",
        "    if len(name) > 3:",
    )?;
    assert_eq!(computed.class, ExposureClass::WeaklyExposed);
    assert_eq!(computed.ripr.infect.state, StageState::Weak);
    assert!(
        computed.activation.missing_discriminators.is_empty(),
        "a computed operand must not become a typed repair target: {:?}",
        computed.activation.missing_discriminators
    );
    assert!(observed(&computed, "name = \"abcd\""));

    let equality = classify_case(
        "def is_zero(value):\n    if value == 0:\n        return True\n    return False\n",
        "from src.subject import is_zero\n\ndef test_is_zero():\n    assert is_zero(5) == False\n",
        2,
        "    if value != 0:",
        "    if value == 0:",
    )?;
    assert_eq!(equality.class, ExposureClass::Exposed);
    assert!(equality.activation.observed_values.is_empty());
    Ok(())
}

/// Without any literal owner argument the gate cannot see the activating
/// input in either direction. #15287: a recognized owner call whose input the
/// analysis cannot read (a reassigned test local, a `*` unpack) is not
/// established to reach the changed boundary, so the strong oracle no longer
/// credits `exposed`; the finding fails closed to `weakly_exposed` and says
/// why, without naming a repair target the unread input may already meet.
#[test]
fn predicate_boundary_without_literal_inputs_fails_closed() -> Result<(), String> {
    for tests in [
        "from src.subject import bulk_discount\n\ndef test_bulk_discount_local():\n    quantity = 150\n    quantity += 1\n    assert bulk_discount(quantity) == 0.15\n",
        "from src.subject import bulk_discount\n\ndef test_bulk_discount_list():\n    assert bulk_discount(*[100]) == 0.15\n",
    ] {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_owner(&finding, "bulk_discount");
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
        assert!(finding.activation.observed_values.is_empty());
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "an unreadable input names no repair target: {:?}",
            finding.activation.missing_discriminators
        );
        assert!(
            format!("{finding:?}").contains(
                "no strong related test call to `bulk_discount` binds a literal argument, and some pass inputs in a form static evidence cannot read (a `*args` unpack, a test local, a parametrize row naming a value), so no call is established to reach the changed boundary of `quantity >= 100`"),
            "{finding:?}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.starts_with("boundary_activation_unresolved: ")),
            "a weak finding carries no unresolved-credit note: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

/// #15287 shape 1 (humanize `clamp`): parametrized rows called as
/// `clamp(*args)` hide every input from the reader, so a `<` -> `<=` flip with
/// no row on the boundary must not read `exposed`. Controls: the same owner
/// called with inline literals keeps its on-boundary `exposed` and its
/// off-boundary `weakly_exposed`.
#[test]
fn star_args_parametrized_rows_do_not_credit_a_boundary_flip() -> Result<(), String> {
    let source = "def clamp(value, floor=None):\n    if floor is not None and value < floor:\n        return f\"<{floor}\"\n    return str(value)\n";
    let (old, new) = (
        "    if floor is not None and value < floor:",
        "    if floor is not None and value <= floor:",
    );
    let star = classify_case(
        source,
        "import pytest\nfrom src.subject import clamp\n\n@pytest.mark.parametrize(\"args, expected\", [([1], \"1\"), ([0.0001, 0.01], \"<0.01\"), ([5, 1], \"5\")])\ndef test_clamp(args, expected):\n    assert clamp(*args) == expected\n",
        2,
        old,
        new,
    )?;
    assert_eq!(star.class, ExposureClass::WeaklyExposed, "{star:?}");
    let off = classify_case(
        source,
        "from src.subject import clamp\n\ndef test_clamp_off():\n    assert clamp(0.0001, 0.01) == \"<0.01\"\n",
        2,
        old,
        new,
    )?;
    assert_eq!(off.class, ExposureClass::WeaklyExposed, "{off:?}");
    let on = classify_case(
        source,
        "from src.subject import clamp\n\ndef test_clamp_on():\n    assert clamp(0.01, 0.01) == \"0.01\"\n",
        2,
        old,
        new,
    )?;
    assert_eq!(on.class, ExposureClass::Exposed, "{on:?}");
    Ok(())
}

/// #15287 shape 2 (packaging `_musllinux`): parametrize rows that name
/// test-module constants are not read as cases, so they are unread inputs,
/// not witnesses. Control: the same constants passed directly are read, and
/// the one on the boundary keeps `exposed`.
#[test]
fn named_constant_rows_do_not_credit_a_boundary_flip() -> Result<(), String> {
    let rows = classify_case(
        DISCOUNT_SOURCE,
        "import pytest\nfrom src.subject import bulk_discount\n\nBELOW = 50\nABOVE = 150\n\n@pytest.mark.parametrize(\"quantity, rate\", [(BELOW, 0.0), (ABOVE, 0.15)])\ndef test_bulk_discount_named(quantity, rate):\n    assert bulk_discount(quantity) == rate\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_eq!(rows.class, ExposureClass::WeaklyExposed, "{rows:?}");
    assert!(
        rows.activation.missing_discriminators.is_empty(),
        "{rows:?}"
    );
    let direct = classify_case(
        DISCOUNT_SOURCE,
        "from src.subject import bulk_discount\n\nBELOW = 50\nAT = 100\n\ndef test_bulk_discount_named():\n    assert bulk_discount(BELOW) == 0.0\n    assert bulk_discount(AT) == 0.15\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_eq!(direct.class, ExposureClass::Exposed, "{direct:?}");
    Ok(())
}

/// #15287 shape 3 (marshmallow `from_timestamp`): a first-statement
/// `value = float(value)` leaves a numeric literal argument equal, so the
/// `-10` the test passes is read through the conversion. It sits off the `0`
/// boundary, so the flip reads weak and names `value == 0`; an on-boundary
/// `0` keeps `exposed`. An `int` conversion of a float literal truncates, so
/// it stays a rebinding the rule cannot see through (the oracle verdict
/// stands with the named limitation).
#[test]
fn coerced_parameter_reads_the_literal_through_the_conversion() -> Result<(), String> {
    let source = "def from_timestamp(value):\n    value = float(value)\n    if value < 0:\n        raise ValueError(\"neg\")\n    return value\n";
    let negative = "import pytest\nfrom src.subject import from_timestamp\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"neg\"):\n        from_timestamp(-10)\n";
    let (old, new) = ("    if value < 0:", "    if value <= 0:");
    let off = classify_edit_case(source, negative, 3, old, new)?;
    // marshmallow's suite also passes an integer above 2**53; `float` may
    // round it, but never onto the `0` bound, so it does not block the read.
    let with_overflow = negative.replace(
        "        from_timestamp(-10)\n",
        "        from_timestamp(-10)\n\ndef test_large():\n    assert from_timestamp(9223372036854775) == 9223372036854776.0\n",
    );
    let overflow = classify_edit_case(source, &with_overflow, 3, old, new)?;
    assert_eq!(overflow.class, ExposureClass::WeaklyExposed, "{overflow:?}");
    assert_eq!(
        overflow
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["value == 0"],
        "the large strong row is read, not refused: {overflow:?}"
    );
    // An `int` coercion of an integer literal is read through too.
    let int_source = source.replace("float(value)", "int(value)");
    let int_off = classify_edit_case(&int_source, negative, 3, old, new)?;
    assert_eq!(int_off.class, ExposureClass::WeaklyExposed, "{int_off:?}");
    // A rebound operand fed through a `*` unpack is unread test input: it
    // fails closed instead of keeping the oracle verdict.
    let star = classify_edit_case(
        &source.replace("float(value)", "abs(value)"),
        "import pytest\nfrom src.subject import from_timestamp\n\n@pytest.mark.parametrize(\"args\", [[-10]])\ndef test_negative(args):\n    with pytest.raises(ValueError, match=\"neg\"):\n        from_timestamp(*args)\n",
        3,
        old,
        new,
    )?;
    assert_eq!(star.class, ExposureClass::WeaklyExposed, "{star:?}");
    assert!(
        star.activation.missing_discriminators.is_empty(),
        "{star:?}"
    );
    // The real owner passes `value` on as a keyword-adjacent argument
    // (`fromtimestamp(value, tz=...)`), which the line reader takes for a
    // tuple target; the parsed body shows it is not a binding.
    let marshmallow = "import datetime as dt\n\n\ndef from_timestamp(value):\n    value = float(value)\n    if value < 0:\n        raise ValueError(\"neg\")\n    try:\n        return dt.datetime.fromtimestamp(value, tz=dt.timezone.utc)\n    except OverflowError as exc:\n        raise ValueError(\"big\") from exc\n";
    let real = classify_edit_case(marshmallow, negative, 6, old, new)?;
    assert_eq!(real.class, ExposureClass::WeaklyExposed, "{real:?}");
    // A float literal whose spelling is not the stored value
    // (`1.0000000000000001` is `1.0`) is refused, so an on-boundary call is
    // never reported as missing the boundary.
    let rounded = classify_edit_case(
        &source.replace("value < 0", "value < 1"),
        "from src.subject import from_timestamp\n\ndef test_one():\n    assert from_timestamp(1.0000000000000001) == 1.0\n",
        3,
        "    if value < 1:",
        "    if value <= 1:",
    )?;
    assert!(
        rounded.activation.missing_discriminators.is_empty(),
        "{rounded:?}"
    );
    assert_eq!(rounded.class, ExposureClass::Exposed, "{rounded:?}");
    // Controls that keep the rebinding unreadable: a second binding, a
    // module that shadows `float`, and a parameter that shadows it.
    for refused in [
        source.replace(
            "    return value\n",
            "    value = abs(value)\n    return value\n",
        ),
        format!("float = int\n{source}"),
        source.replace("(value):", "(value, float=abs):"),
    ] {
        let line = refused
            .lines()
            .position(|text| text == old)
            .map_or(0, |i| i + 1);
        let finding = classify_edit_case(&refused, negative, line, old, new)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{refused}: {finding:?}"
        );
    }
    assert_eq!(off.class, ExposureClass::WeaklyExposed, "{off:?}");
    assert_eq!(
        off.activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["value == 0"],
        "{off:?}"
    );
    let on = classify_edit_case(
        source,
        "from src.subject import from_timestamp\n\ndef test_zero():\n    assert from_timestamp(0) == 0.0\n",
        3,
        old,
        new,
    )?;
    assert_eq!(on.class, ExposureClass::Exposed, "{on:?}");
    let truncating = classify_edit_case(
        &source.replace("float(value)", "int(value)"),
        "import pytest\nfrom src.subject import from_timestamp\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"neg\"):\n        from_timestamp(-10.5)\n",
        3,
        old,
        new,
    )?;
    assert_eq!(truncating.class, ExposureClass::Exposed, "{truncating:?}");
    assert!(
        truncating
            .evidence
            .iter()
            .any(|line| line.starts_with("boundary_activation_unresolved: ")),
        "{truncating:?}"
    );
    Ok(())
}

/// Import aliases are followed when binding call arguments.
#[test]
fn predicate_boundary_follows_import_alias_calls() -> Result<(), String> {
    let finding = classify_case(
        DISCOUNT_SOURCE,
        "from src.subject import bulk_discount as bd\n\ndef test_alias_at_threshold():\n    assert bd(100) == 0.15\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Every Python argument must evaluate before its owner can observe the boundary.
#[test]
fn boundary_credit_requires_a_bound_sibling_argument() -> Result<(), String> {
    let source = "def price(amount, spare=None):\n    if amount >= 100:\n        return 'high'\n    return 'low'\n";
    for (body, exposed) in [
        ("assert price(100, missing) == 'low'", false),
        ("assert price(100, spare=missing) == 'low'", false),
        (
            "assert price(100, missing) == 'low'\n    assert price(100, 1) == 'low'",
            false,
        ),
        ("assert price(100, 1 / 0) == 'low'", false),
        (
            "if False:\n        price(100, missing)\n    assert price(100, 1) == 'low'",
            true,
        ),
        (
            "try:\n        price(100, missing)\n    except NameError:\n        pass\n    assert price(100, 1) == 'low'",
            true,
        ),
        (
            "spare = [1, 2]\n    assert price(100, spare) == 'low'",
            true,
        ),
        ("assert price(100, {[]}) == 'low'", false),
        ("assert price(100, {([],): 1}) == 'low'", false),
        ("assert price(100, {('tag',): [1]}) == 'low'", true),
        (
            "spare = missing\n    assert price(100, spare) == 'low'",
            false,
        ),
        (
            "spare = 1 / 0\n    assert price(100, spare) == 'low'",
            false,
        ),
        ("assert price(100, [missing]) == 'low'", false),
        ("assert price(100, unknown=missing) == 'low'", false),
        ("assert price(100, 1, missing) == 'low'", false),
        ("assert price(100, {'tag': 1}) == 'low'", true),
        ("assert price(100, 1) == 'low'", true),
        (
            "spare = 1\n    assert price(100, spare=spare) == 'low'",
            true,
        ),
        ("assert price(100) == 'low'", true),
        ("assert price(*args) == 'low'", false),
        (
            "assert price(100, missing) == 'low'\n\ndef test_valid():\n    assert price(100, 1) == 'low'",
            true,
        ),
    ] {
        let tests = format!("from src.subject import price\n\ndef test_price():\n    {body}\n");
        let finding = classify_case(
            source,
            &tests,
            2,
            "    if amount > 100:",
            "    if amount >= 100:",
        )?;
        assert_owner(&finding, "price");
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{body}: {finding:?}"
        );
        assert_eq!(
            observed(&finding, "amount == 100"),
            exposed,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

/// A strong return-value assertion must establish its call, including inside a guard.
#[test]
fn unread_sibling_cannot_credit_the_generic_return_oracle() -> Result<(), String> {
    let source = "def price(amount, spare=None):\n    if amount >= 100:\n        return 'new'\n    return 'high'\n";
    for (argument, exposed) in [("missing", false), ("1 / 0", false), ("1", true)] {
        let tests = format!(
            "from src.subject import price\n\ndef test_price():\n    assert price(100, {argument}) == 'low'\n"
        );
        let finding = classify_replaced_case(
            source,
            &tests,
            3,
            "        return 'low'",
            "        return 'new'",
        )?;
        assert_owner(&finding, "price");
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{argument}: {finding:?}"
        );
    }
    let mixed = "from src.subject import price\n\ndef test_bad():\n    assert price(100, missing) == 'low'\n\ndef test_off():\n    assert price(10, 1) == 'high'\n";
    let finding = classify_replaced_case(
        source,
        mixed,
        3,
        "        return 'low'",
        "        return 'new'",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let two_calls = "from src.subject import price\n\ndef test_price():\n    spare = 1 / 0\n    assert price(100, spare) == 'low'\n    assert price(*args) == 'low'\n";
    let finding = classify_replaced_case(
        source,
        two_calls,
        3,
        "        return 'low'",
        "        return 'new'",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A generic oracle needs all explicit arguments even without a literal
/// sibling, including when a method receiver is supplied implicitly.
#[test]
fn unread_method_and_name_only_calls_withhold_oracle_credit() -> Result<(), String> {
    for (source, test, line, old, new, exposed) in [
        (
            "def price(amount):\n    return 'new'\n",
            "from src.subject import price\n\ndef test_price():\n    assert price(100, extra=1) == 'old'\n",
            2,
            "    return 'old'",
            "    return 'new'",
            false,
        ),
        (
            "def price(amount, spare=None):\n    return 'new'\n",
            "from src.subject import price\n\ndef test_price():\n    assert price(100, extra=1) == 'old'\n",
            2,
            "    return 'old'",
            "    return 'new'",
            false,
        ),
        (
            "def price(amount, spare=None, **extras):\n    return 'new'\n",
            "from src.subject import price\n\ndef test_price():\n    assert price(100, extra=1) == 'old'\n",
            2,
            "    return 'old'",
            "    return 'new'",
            true,
        ),
        (
            "def price(amount, spare=None):\n    return 'new'\n",
            "from src.subject import price\n\ndef test_price():\n    assert price(missing_amount, missing_spare) == 'old'\n",
            2,
            "    return 'old'",
            "    return 'new'",
            false,
        ),
        (
            "class Shop:\n    def price(self, amount, spare=None):\n        return 'new'\n",
            "from src.subject import Shop\n\ndef test_price():\n    shop = Shop()\n    assert shop.price(100, missing) == 'old'\n",
            3,
            "        return 'old'",
            "        return 'new'",
            false,
        ),
        (
            "class Shop:\n    def price(self, amount, spare=None):\n        return 'new'\n",
            "from src.subject import Shop\n\ndef test_price():\n    shop = Shop()\n    assert shop.price(100, 1) == 'old'\n",
            3,
            "        return 'old'",
            "        return 'new'",
            true,
        ),
    ] {
        let finding = classify_replaced_case(source, test, line, old, new)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{test}: {finding:?}"
        );
    }
    Ok(())
}

/// Helper classes execute during import. A function-local class executes only
/// when the containing function is called.
#[test]
fn helper_class_case_id_controls_module_collection() -> Result<(), String> {
    for (prefix, row, exposed) in [
        ("class Helper:", "pytest.param(7, id=MISSING)", false),
        ("class Helper:", "(pytest.param(7, id=MISSING),)", false),
        ("class Helper:", "[pytest.param(7, id='ok')]", true),
        ("class Helper:", "pytest.param(7, id='ok')", true),
        (
            "if True:\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            false,
        ),
        (
            "if False:\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            true,
        ),
        (
            "class Helper:\n    if True:",
            "pytest.param(7, id=MISSING)",
            false,
        ),
        (
            "class Helper:\n    if False:",
            "pytest.param(7, id=MISSING)",
            true,
        ),
        (
            "if False:\n    pass\nelse:\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            false,
        ),
        (
            "if True:\n    pass\nelse:\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            true,
        ),
        (
            "class Outer:\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            false,
        ),
        (
            "def unused():\n    class Helper:",
            "pytest.param(7, id=MISSING)",
            true,
        ),
    ] {
        let indent = if prefix.contains('\n') {
            "        "
        } else {
            "    "
        };
        let tests = format!(
            "import pytest\nfrom src.subject import bulk_discount\n{prefix}\n{indent}@pytest.mark.parametrize('q', [{row}])\n{indent}def ordinary(self, q):\n{indent}    return q\n\ndef test_edge():\n    assert bulk_discount(100) == 0.0\n"
        );
        let finding = classify_case(
            DISCOUNT_SOURCE,
            &tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{prefix} {row}: {finding:?}"
        );
    }
    Ok(())
}

/// Case IDs are evaluated before any test in the module can be collected.
#[test]
fn boundary_credit_requires_an_established_case_id() -> Result<(), String> {
    for (id, exposed) in [
        ("missing", false),
        ("LATE", false),
        ("42", false),
        ("'edge'", true),
        ("LABEL", true),
        ("str(42)", true),
        ("pytest.HIDDEN_PARAM", true),
        ("1 / 0", false),
        ("None", true),
    ] {
        let tests = format!(
            "import pytest\nfrom src.subject import bulk_discount\nLABEL = 'label'\n\n@pytest.mark.parametrize('q', [pytest.param(50, id={id})])\ndef test_off(q):\n    assert bulk_discount(q) == 0.0\n\ndef test_edge():\n    assert bulk_discount(100) == 0.0\nLATE = 'late'\n"
        );
        let finding = classify_case(
            DISCOUNT_SOURCE,
            &tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_owner(&finding, "bulk_discount");
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{id}: {finding:?}"
        );
        assert_eq!(
            observed(&finding, "quantity == 100"),
            exposed,
            "{id}: {finding:?}"
        );
    }
    Ok(())
}

/// #4559: a parametrized test whose cases never sit on the changed boundary
/// is not `exposed`. Before the fix `bulk_discount(quantity)` bound nothing,
/// activation stayed unresolved and the exact oracle credited `exposed`,
/// while the `>` -> `>=` mutant survives both cases.
#[test]
fn parametrize_cases_off_boundary_are_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        DISCOUNT_SOURCE,
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity, rate\", [(50, 0.0), pytest.param(150, 0.15, id=\"bulk\")])\ndef test_bulk_discount(quantity, rate):\n    assert bulk_discount(quantity) == rate\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_owner(&finding, "bulk_discount");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(
        missing_boundary(&finding, "quantity == 100"),
        Some(
            "No strong related test call places quantity equal to 100; observed quantity values: 150, 50"
        )
    );
    assert!(observed(&finding, "quantity = 50"), "{finding:?}");
    assert!(observed(&finding, "quantity = 150"), "{finding:?}");
    Ok(())
}

/// #10842: a rewrite that keeps the predicate on every integer
/// (`amount >= 100` -> `amount > 99`) changes no behavior, so its truth is
/// a wrong version of the new line. One row on the equality point catches
/// the operator flip but not mutmut's `n + 1` shift of the bound
/// (`amount > 100`), so `exposed` also needs the row where the shifted bound
/// differs. A behavior change keeps the equality rule, and a shift that lands
/// on the equality point (`amount < 100`) needs no further row.
#[test]
fn an_integer_equivalent_rewrite_needs_the_row_its_shifted_bound_moves_to() -> Result<(), String> {
    let finding = |new: &str, old: &str, rows: &str| {
        let source = format!("def fee(amount):\n    if {new}:\n        return 0\n    return 5\n");
        let tests = format!(
            "import pytest\nfrom src.subject import fee\n\n@pytest.mark.parametrize(\"amount, expected\", [{rows}])\ndef test_fee(amount, expected):\n    assert fee(amount) == expected\n"
        );
        classify_case(
            &source,
            &tests,
            2,
            &format!("    if {old}:"),
            &format!("    if {new}:"),
        )
    };
    for (new, old) in [
        ("amount > 99", "amount >= 100"),
        ("99 < amount", "amount >= 100"),
        ("amount <= 99", "amount < 100"),
        ("99 >= amount", "100 > amount"),
    ] {
        let one_row = finding(new, old, "(99, 5)")?;
        assert_eq!(
            one_row.class,
            ExposureClass::WeaklyExposed,
            "{new}: {one_row:?}"
        );
        assert!(
            missing_boundary(&one_row, "amount == 100").is_some(),
            "{new}: {one_row:?}"
        );
        let both = finding(new, old, "(99, 5), (100, 0)")?;
        assert_eq!(both.class, ExposureClass::Exposed, "{new}: {both:?}");
    }
    // Controls: a behavior change, and a shift onto the equality point.
    for (new, old, row) in [
        ("amount > 99", "amount >= 99", "(99, 5)"),
        ("amount < 100", "amount <= 99", "(100, 5)"),
        ("amount >= 100", "amount > 99", "(100, 0)"),
    ] {
        let control = finding(new, old, row)?;
        assert_eq!(control.class, ExposureClass::Exposed, "{new}: {control:?}");
    }
    // 99 takes the same branch with both conditions, so it notices nothing
    // (#23015).
    let missed = finding(
        "amount > 99 or amount == 7",
        "amount >= 100 and amount == 7",
        "(99, 5)",
    )?;
    assert_eq!(missed.class, ExposureClass::WeaklyExposed, "{missed:?}");
    // A conditional return: the same rewrite needs the shifted row, but one
    // that also changes a branch value is a behavior change.
    let conditional = |old_else: &str| {
        classify_case(
            "def fee(amount):\n    return 0 if amount > 99 else 5\n",
            "import pytest\nfrom src.subject import fee\n\n@pytest.mark.parametrize(\"amount, expected\", [(99, 5)])\ndef test_fee(amount, expected):\n    assert fee(amount) == expected\n",
            2,
            &format!("    return 0 if amount >= 100 else {old_else}"),
            "    return 0 if amount > 99 else 5",
        )
    };
    let rewrite = conditional("5")?;
    assert_eq!(rewrite.class, ExposureClass::WeaklyExposed, "{rewrite:?}");
    assert!(
        missing_boundary(&rewrite, "amount == 100").is_some(),
        "{rewrite:?}"
    );
    let changed = conditional("6")?;
    assert_eq!(changed.class, ExposureClass::Exposed, "{changed:?}");
    Ok(())
}

/// Positive control for #4559: one case on the boundary keeps `exposed`, also
/// through a stacked decorator (the cases are the product).
#[test]
fn parametrize_case_on_boundary_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        DISCOUNT_SOURCE,
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity, rate\", [(50, 0.0), (100, 0.15)])\n@pytest.mark.parametrize(\"unused\", [\"a\", \"b\"])\ndef test_bulk_discount(quantity, rate, unused):\n    assert bulk_discount(quantity) == rate\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_owner(&finding, "bulk_discount");
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(observed(&finding, "quantity == 100"), "{finding:?}");
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

/// Shapes whose cases are not statically certain bind no case value:
/// argvalues named by a variable and an argname the test body rebinds before
/// the call. Since #15287 that unread input fails closed to weak.
#[test]
fn uncertain_parametrize_cases_fail_closed() -> Result<(), String> {
    let tests = "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [50])\ndef test_bulk_discount(quantity):\n    quantity = quantity * 2\n    assert bulk_discount(quantity) == 0.0\n";
    let finding = classify_case(
        DISCOUNT_SOURCE,
        tests,
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_owner(&finding, "bulk_discount");
    // #15287: argvalues the reader cannot certify are unreadable inputs,
    // which fail closed instead of keeping the oracle's `exposed`.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{tests}");
    Ok(())
}

/// #10832: a test that unpacks a tuple argname first (`quantity, rate =
/// case`) is the test parametrized by the unpacked names, so its rows meet
/// the same boundary-reach check as split argnames. Off-boundary rows read
/// `weakly_exposed` (before the fix the owner call's `quantity` matched no
/// argname and the unresolved activation kept `exposed`), an on-boundary row
/// stays `exposed`, and a mark overriding a same-named fixture reads the
/// mark's rows, not the fixture's.
#[test]
fn a_leading_unpack_of_a_tuple_argname_reads_its_rows() -> Result<(), String> {
    let module = |rows: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", {rows})\ndef test_bulk_discount(case):\n    quantity, rate = case\n    assert bulk_discount(quantity) == rate\n"
        )
    };
    let method = |rows: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\nclass TestBulk:\n    @pytest.mark.parametrize(\"case\", {rows})\n    def test_bulk_discount(self, case):\n        \"\"\"Rows.\"\"\"\n        quantity, rate = case  # unpack\n        assert bulk_discount(quantity) == rate\n"
        )
    };
    let overriding = |rows: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.fixture(params=[(100, 0.0), (101, 0.15)])\ndef case(request):\n    return request.param\n\n@pytest.mark.parametrize(\"case\", {rows})\ndef test_bulk_discount(case):\n    quantity, rate = case\n    assert bulk_discount(quantity) == rate\n"
        )
    };
    let classify = |tests: &str| {
        classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )
    };
    for (shape, tests) in [
        ("module", module("[(50, 0.0), (500, 0.15)]")),
        ("method", method("[(50, 0.0), (500, 0.15)]")),
        ("override", overriding("[(50, 0.0), (500, 0.15)]")),
    ] {
        let finding = classify(&tests)?;
        assert_owner(&finding, "bulk_discount");
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{shape}: {finding:?}"
        );
        assert!(observed(&finding, "quantity = 50"), "{shape}: {finding:?}");
        assert!(observed(&finding, "quantity = 500"), "{shape}: {finding:?}");
    }
    for (shape, tests) in [
        ("module", module("[(50, 0.0), (100, 0.0)]")),
        ("method", method("[(100, 0.0)]")),
    ] {
        let finding = classify(&tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{shape}: {finding:?}"
        );
        assert!(
            observed(&finding, "quantity == 100"),
            "{shape}: {finding:?}"
        );
    }
    // A bare target takes the whole literal row.
    let bare = |rows: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", {rows})\ndef test_bulk_discount(case):\n    quantity = case\n    assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let finding = classify(&bare("[50, 500]"))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(observed(&finding, "quantity = 500"), "{finding:?}");
    let finding = classify(&bare("[50, 100]"))?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // A row element that shadows the owner: the test calls `fake`, so the
    // on-boundary row must not credit the owner (review of #10840).
    let finding = classify(
        "import pytest\nfrom src.subject import bulk_discount\n\ndef fake(q):\n    return 0.0\n\n@pytest.mark.parametrize(\"case\", [(100, 0.0, fake)])\ndef test_bulk_discount(case):\n    quantity, rate, bulk_discount = case\n    assert bulk_discount(quantity) == rate\n",
    )?;
    assert!(!observed(&finding, "quantity == 100"), "{finding:?}");
    // Shapes the unpack cannot pin stay unread: a row of another arity, a
    // starred row, a mutable list row a fixture could change, a name in a
    // row, a wrapping decorator that may pass another row, a later use of
    // the argname, a rebound target, a target that is another parameter,
    // and an unpack sharing its line.
    for tests in [
        module("[(50, 0.0), (500, 0.1, 1)]"),
        module("[(50, 0.0), (*REST, 0.0)]"),
        module("[(50, 0.0), [500, 0.1]]"),
        module("[(50, 0.0), (LIMIT, 0.1)]"),
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", [(50, 0.0)])\n@swap_case\ndef test_bulk_discount(case):\n    quantity, rate = case\n    assert bulk_discount(quantity) == rate\n".to_string(),
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", [(50, 0.0)])\ndef test_bulk_discount(case):\n    quantity, rate = case\n    assert bulk_discount(quantity) == rate, case\n".to_string(),
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", [(50, 0.0)])\ndef test_bulk_discount(case):\n    quantity, rate = case\n    quantity = 100\n    assert bulk_discount(quantity) == rate\n".to_string(),
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case, quantity\", [((50, 0.0), 1)])\ndef test_bulk_discount(case, quantity):\n    quantity, rate = case\n    assert bulk_discount(quantity) == rate\n".to_string(),
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"case\", [(50, 0.0)])\ndef test_bulk_discount(case):\n    quantity, rate = case; assert bulk_discount(quantity) == rate\n".to_string(),
    ] {
        let finding = classify(&tests)?;
        assert!(
            !observed(&finding, "quantity = 50"),
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

/// `indirect=True` routes the case value through a fixture of that name, so
/// the test reads whatever the fixture returns: the fixture limit applies as
/// it does to any unread fixture, and a parametrize mark does not lift it
/// (#9619).
#[test]
fn an_indirect_parametrize_argname_is_an_unresolved_fixture() -> Result<(), String> {
    let module = |mark: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [50]{mark})\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let class = |mark: &str| {
        format!(
            "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [50]{mark})\nclass TestBulk:\n    def test_bulk_discount(self, quantity):\n        assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let limit = |tests: &str| -> Result<_, String> {
        Ok(classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?
        .static_limit_kind)
    };
    // A value the read cannot settle (#10685) may route the name too, and so
    // may a positional `indirect` or a splat that can carry one.
    for mark in [
        ", indirect=True",
        ", indirect=IND",
        ", indirect=[\"quantity\"]",
        ", indirect=[NAME]",
        ", indirect=routes()",
        ", indirect=1",
        ", True",
        ", IND",
        ", **{\"indirect\": True}",
        ", *REST",
    ] {
        for (shape, tests) in [("module", module(mark)), ("class", class(mark))] {
            assert_eq!(
                limit(&tests)?,
                Some(crate::domain::StaticLimitKind::UnresolvedPytestFixture),
                "{shape}{mark}"
            );
        }
    }
    // Marks pytest refuses at collection (#10867): the test never runs, so
    // it carries the collection-error activation control and lends nothing.
    // A test that provably never runs is no evidence, so the finding is a
    // gap with no limit rather than an unestablished-activation abstention.
    for mark in [
        ", indirect=None",
        ", indirect=[\"other\"]",
        ", indirect=(\"quantity\", \"other\")",
    ] {
        for (shape, tests) in [("module", module(mark)), ("class", class(mark))] {
            let finding = classify_case(
                DISCOUNT_SOURCE,
                &tests,
                2,
                "    if quantity > 100:",
                "    if quantity >= 100:",
            )?;
            assert_eq!(finding.static_limit_kind, None, "{shape}{mark}");
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{shape}{mark}");
            assert!(
                finding
                    .evidence
                    .iter()
                    .any(|line| line.starts_with("related_test_never_runs:")),
                "{shape}{mark}: {:?}",
                finding.evidence
            );
        }
    }
    // A mark the read cannot pin to pytest (`import mylib as pytest`) is not
    // a pytest collection error: its argname stays an unsettled fixture.
    for mark in [", indirect=None", ", indirect=[\"other\"]"] {
        let tests = module(mark).replace("import pytest\n", "import mylib as pytest\n");
        assert_eq!(
            limit(&tests)?,
            Some(crate::domain::StaticLimitKind::UnresolvedPytestFixture),
            "mylib{mark}"
        );
    }
    // Control: values that leave the name direct keep it a pytest value.
    for mark in [
        ", indirect=False",
        ", indirect=()",
        ", indirect=[]",
        ", False",
    ] {
        for (shape, tests) in [("module", module(mark)), ("class", class(mark))] {
            assert_eq!(limit(&tests)?, None, "{shape}{mark}");
        }
    }
    Ok(())
}

/// #10685: pytest's parametrize reached through an import alias, a module
/// name holding the mark, or argnames and `indirect` named by a module value
/// still supplies the case value directly, so the argname is not an
/// unresolved fixture. A name the read cannot pin to pytest's mark (another
/// `mark`, a rebound or later binding, a class-body name) keeps the limit.
#[test]
fn a_parametrize_mark_read_through_a_name_supplies_a_direct_value() -> Result<(), String> {
    let module = |prelude: &str, decorator: &str| {
        format!(
            "{prelude}\nfrom src.subject import bulk_discount\n\n@{decorator}\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let method = |prelude: &str, decorator: &str| {
        format!(
            "{prelude}\nfrom src.subject import bulk_discount\n\nclass TestBulk:\n    @{decorator}\n    def test_bulk_discount(self, quantity):\n        assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let class = |prelude: &str, decorator: &str| {
        format!(
            "{prelude}\nfrom src.subject import bulk_discount\n\n@{decorator}\nclass TestBulk:\n    def test_bulk_discount(self, quantity):\n        assert bulk_discount(quantity) == 0.0\n"
        )
    };
    let limit = |tests: &str| -> Result<_, String> {
        Ok(classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?
        .static_limit_kind)
    };
    let direct = [
        (
            "import pytest as pt",
            "pt.mark.parametrize(\"quantity\", [50])",
        ),
        (
            "from pytest import mark as m",
            "m.parametrize(\"quantity\", [50])",
        ),
        (
            "import pytest\n\ncases = pytest.mark.parametrize(\"quantity\", [50])",
            "cases",
        ),
        (
            "import pytest as pt\n\ncases = pt.mark.parametrize(\"quantity\", [50])",
            "cases",
        ),
        (
            "import pytest\n\nparametrize = pytest.mark.parametrize",
            "parametrize(\"quantity\", [50])",
        ),
        (
            "import pytest\n\nNAMES = \"quantity\"",
            "pytest.mark.parametrize(NAMES, [50])",
        ),
        (
            "import pytest\n\nNAMES = (\"quantity\",)",
            "pytest.mark.parametrize(NAMES, [(50,)])",
        ),
        (
            "import pytest\n\nIND = False",
            "pytest.mark.parametrize(\"quantity\", [50], indirect=IND)",
        ),
    ];
    for (prelude, decorator) in direct {
        for (shape, tests) in [
            ("module", module(prelude, decorator)),
            ("method", method(prelude, decorator)),
            ("class", class(prelude, decorator)),
        ] {
            assert_eq!(limit(&tests)?, None, "{shape}: {tests}");
        }
    }
    let limited = [
        // Another library's `mark`, or `pt` bound to something else.
        (
            "from mylib import mark",
            "mark.parametrize(\"quantity\", [50])",
        ),
        (
            "import mylib as pt",
            "pt.mark.parametrize(\"quantity\", [50])",
        ),
        // A module name rebound later, or `global`-rebound in a function.
        (
            "import pytest\n\ncases = pytest.mark.parametrize(\"quantity\", [50])\ncases = pytest.mark.slow",
            "cases",
        ),
        (
            "import pytest\n\ncases = pytest.mark.parametrize(\"quantity\", [50])\n\ndef reset():\n    global cases\n    cases = pytest.mark.slow",
            "cases",
        ),
        // A module value naming a call, not the mark itself.
        (
            "import pytest\n\nparametrize = pytest.mark.parametrize(\"other\", [1])",
            "parametrize(\"quantity\", [50])",
        ),
        (
            "import pytest\n\nIND = True",
            "pytest.mark.parametrize(\"quantity\", [50], indirect=IND)",
        ),
        // A module list may change before the decorator runs.
        (
            "import pytest\n\nIND = []\nIND.append(\"quantity\")",
            "pytest.mark.parametrize(\"quantity\", [50], indirect=IND)",
        ),
        (
            "import pytest\n\nNAMES = [\"quantity\"]",
            "pytest.mark.parametrize(NAMES, [(50,)])",
        ),
        // The alias root is rebound after its import (Devin review).
        (
            "import pytest as pt\nimport other\n\npt = other",
            "pt.mark.parametrize(\"quantity\", [50])",
        ),
        (
            "from pytest import mark as m\nfrom other import mark as m",
            "m.parametrize(\"quantity\", [50])",
        ),
    ];
    for (prelude, decorator) in limited {
        for (shape, tests) in [
            ("module", module(prelude, decorator)),
            ("method", method(prelude, decorator)),
            ("class", class(prelude, decorator)),
        ] {
            assert_eq!(
                limit(&tests)?,
                Some(crate::domain::StaticLimitKind::UnresolvedPytestFixture),
                "{shape}: {tests}"
            );
        }
    }
    // A class-body name shadows the module's mark (or its import root) for
    // the methods it decorates, and a module binding after the test is not
    // yet bound.
    for tests in [
        "import pytest as pt\nimport other\nfrom src.subject import bulk_discount\n\nclass TestBulk:\n    pt = other\n\n    @pt.mark.parametrize(\"quantity\", [50])\n    def test_bulk_discount(self, quantity):\n        assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\ncases = pytest.mark.parametrize(\"quantity\", [50])\n\nclass TestBulk:\n    cases = pytest.mark.slow\n\n    @cases\n    def test_bulk_discount(self, quantity):\n        assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@cases\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity) == 0.0\n\ncases = pytest.mark.parametrize(\"quantity\", [50])\n",
    ] {
        assert_eq!(
            limit(tests)?,
            Some(crate::domain::StaticLimitKind::UnresolvedPytestFixture),
            "{tests}"
        );
    }
    Ok(())
}

/// #4612 review: an on-boundary case does not count as observed when the
/// case may never run (`marks=` skip), when the name reaching the owner call
/// may be another binding (a lambda parameter, a tuple or loop target), or
/// when the test is a unittest method, which pytest does not parametrize.
#[test]
fn shadowed_or_unrun_parametrize_cases_are_not_observed() -> Result<(), String> {
    for tests in [
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [50, pytest.param(100, marks=pytest.mark.skip)])\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    check = lambda quantity: bulk_discount(quantity) == 0.0\n    assert check(50)\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    for _, quantity in [(0, 50)]:\n        assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    _, quantity = (0, 50)\n    assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    tags[\"#\"], quantity = \"x\", 50\n    assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    with ctx() as (_, quantity):\n        assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    for (\n        _, quantity\n    ) in [(0, 50)]:\n        assert bulk_discount(quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    assert all(bulk_discount(quantity) == 0.0 for quantity in [50])\n",
        "import pytest\nimport unittest\nfrom src.subject import bulk_discount\n\nclass TestBulk(unittest.TestCase):\n    @pytest.mark.parametrize(\"quantity\", [100])\n    def test_bulk_discount(self, quantity):\n        self.assertEqual(bulk_discount(quantity), 0.0)\n",
    ] {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert!(
            !observed(&finding, "quantity == 100"),
            "{tests}: {finding:?}"
        );
    }
    // Positive controls: a keyword argument passing the case name, and an
    // `=` inside the assertion message, are not rebindings, so the
    // on-boundary case is still observed.
    for tests in [
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity=quantity) == 0.0\n",
        "import pytest\nfrom src.subject import bulk_discount\n\n@pytest.mark.parametrize(\"quantity\", [100])\ndef test_bulk_discount(quantity):\n    assert bulk_discount(quantity) == 0.0, \"rate=0\"\n",
    ] {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert!(
            observed(&finding, "quantity == 100"),
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

/// #4565: `patch.object(module, "owner")` replaces the owner, so the call in
/// the test hits the mock. It is the same runtime substitution limit as
/// `monkeypatch.setattr`, in context-manager and decorator form; the same
/// test without the patch is not limited.
#[test]
fn patch_object_on_the_owner_is_a_mocked_module_limit() -> Result<(), String> {
    let cases = [
        (
            "from unittest import mock\nfrom src import subject\n\ndef test_bulk():\n    with mock.patch.object(subject, \"bulk_discount\", return_value=0.15):\n        assert subject.bulk_discount(100) == 0.15\n",
            ExposureClass::StaticUnknown,
        ),
        (
            "from unittest.mock import patch\nfrom src import subject\n\n@patch.object(subject, \"bulk_discount\", return_value=0.15)\ndef test_bulk(mocked):\n    assert subject.bulk_discount(100) == 0.15\n",
            ExposureClass::StaticUnknown,
        ),
        (
            "from src import subject\n\ndef test_bulk():\n    assert subject.bulk_discount(100) == 0.15\n",
            ExposureClass::Exposed,
        ),
        // `dispatch.object(` is not `patch.object(`.
        (
            "from src import subject\n\ndef test_bulk():\n    dispatch.object(subject)\n    dispatch(subject)\n    assert subject.bulk_discount(100) == 0.15\n",
            ExposureClass::Exposed,
        ),
    ];
    for (tests, expected) in cases {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_owner(&finding, "bulk_discount");
        assert_eq!(finding.class, expected, "{tests}");
    }
    Ok(())
}

/// #4567: an exact assertion on the owner's own output credits `exposed`
/// whether the call goes through the owner's module, a result local bound
/// once from the call, or a function-local import. Before the fix these read
/// as "does not observe the changed owner's output" and stayed weak.
#[test]
fn module_qualified_and_result_local_owner_output_is_observed() -> Result<(), String> {
    for tests in [
        "from src import subject\n\ndef test_bulk():\n    assert subject.bulk_discount(100) == 0.15\n",
        "import src.subject as s\n\ndef test_bulk():\n    assert s.bulk_discount(100) == 0.15\n",
        "import src\n\ndef test_bulk():\n    assert src.subject.bulk_discount(100) == 0.15\n",
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    rate = bulk_discount(100)\n    assert rate == 0.15\n",
        "from src import subject\n\ndef test_bulk():\n    rate = subject.bulk_discount(100)\n    assert rate == 0.15\n",
        "def test_bulk():\n    from src.subject import bulk_discount\n    assert bulk_discount(100) == 0.15\n",
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    rate = bulk_discount(\n        100,\n    )  # whole call\n    assert rate == 0.15\n",
        "def test_bulk():\n    import src.subject as s\n    assert s.bulk_discount(100) == 0.15\n",
    ] {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_owner(&finding, "bulk_discount");
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
        assert!(
            observed(&finding, "quantity == 100"),
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

/// #22151: when a listed strong assertion is marked "could not confirm", the
/// reason says so and names the test. It must not say the assertion misses the
/// owner's output. An assertion on something else keeps the plain request.
#[test]
fn an_unconfirmed_strong_assertion_is_not_called_blind() -> Result<(), String> {
    let source = "def pair(n):\n    return [1, n]\n";
    let classify =
        |tests: &str| classify_case(source, tests, 2, "    return [n, 1]", "    return [1, n]");
    let unconfirmed = classify(
        "from src.subject import pair\n\ndef test_pair():\n    assert sorted(pair(2)) == [1, 2]\n",
    )?;
    assert_eq!(unconfirmed.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        unconfirmed.related_tests[0].miss,
        Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed)
    );
    assert_eq!(
        unconfirmed.missing,
        vec![
            "A strong Python oracle reaches `pair`, but ripr cannot tell whether it would notice this change. Break the changed line and run `test_pair` (tests/test_subject.py:3); if it still passes, check that a test runs `pair`, and add an assertion that fails when the line is wrong.".to_string()
        ]
    );

    let elsewhere = classify(
        "from src.subject import pair\n\ndef test_pair():\n    pair(2)\n    total = 1 + 1\n    assert total == 2\n",
    )?;
    assert_eq!(elsewhere.class, ExposureClass::WeaklyExposed);
    assert_eq!(elsewhere.related_tests[0].miss, None);
    assert!(
        elsewhere.missing[0].contains("does not observe the changed owner's output"),
        "{:?}",
        elsewhere.missing
    );
    Ok(())
}

/// #22151: a changed branch condition can alter anything the test reads later,
/// so an assertion with no reason of its own is not called blind either. The
/// same assertion after a changed store keeps the plain request.
#[test]
fn a_changed_condition_never_calls_a_strong_assertion_blind() -> Result<(), String> {
    let source = "class Cache:\n    def __init__(self):\n        self.count = 0\n        self.saved = []\n\n    def write(self, row):\n        self.count += 1\n        if self.count >= 2:\n            self.saved.append(row)\n";
    let test = "from src.subject import Cache\n\ndef test_write():\n    cache = Cache()\n    cache.write(1)\n    cache.write(2)\n    assert list(cache.saved) == [2]\n";
    let condition = classify_case(
        source,
        test,
        8,
        "        if self.count > 2:",
        "        if self.count >= 2:",
    )?;
    assert_eq!(condition.class, ExposureClass::WeaklyExposed);
    assert_eq!(condition.related_tests[0].miss, None);
    assert_eq!(
        condition.missing[0],
        "A strong Python oracle reaches `write`, but ripr cannot tell whether it would notice this change. Break the changed line and run `test_write` (tests/test_subject.py:3); if it still passes, check that a test runs `write`, and add an assertion that fails when the line is wrong."
    );

    let store = classify_case(
        source,
        test,
        7,
        "        self.count += 2",
        "        self.count += 1",
    )?;
    assert_eq!(store.class, ExposureClass::WeaklyExposed);
    assert!(
        store.missing[0].contains("does not observe the changed owner's output"),
        "{:?}",
        store.missing
    );
    Ok(())
}

/// Discriminating negatives for #4567. The boundary gate still applies to a
/// module-qualified call (off-boundary input stays weak and names the
/// boundary), a result local that is rebound is not the owner's output, and a
/// same-named function from another module carries no identity.
#[test]
fn module_call_credit_keeps_boundary_and_identity_guards() -> Result<(), String> {
    let off_boundary = classify_case(
        DISCOUNT_SOURCE,
        "from src import subject\n\ndef test_bulk():\n    assert subject.bulk_discount(150) == 0.15\n",
        2,
        "    if quantity > 100:",
        "    if quantity >= 100:",
    )?;
    assert_eq!(off_boundary.class, ExposureClass::WeaklyExposed);
    assert!(
        missing_boundary(&off_boundary, "quantity == 100").is_some(),
        "{off_boundary:?}"
    );
    for tests in [
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    rate = bulk_discount(100)\n    rate += 0\n    assert rate == 0.15\n",
        "from src import other\n\ndef test_bulk():\n    assert other.bulk_discount(100) == 0.15\n",
        // The local holds the owner's result only on some paths.
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    rate = bulk_discount(100) or 0.15\n    assert rate == 0.15\n",
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    rate = bulk_discount(100) if FLAG else 0.15\n    assert rate == 0.15\n",
        // A keyword argument inside a multi-line call is not an assignment,
        // also after a docstring with an odd count of one quote character.
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    check(\n        rate=bulk_discount(100)\n    )\n    assert rate == 0.15\n",
        "from src.subject import bulk_discount\n\ndef test_bulk():\n    \"\"\"It's the rate.\"\"\"\n    check(\n        rate=bulk_discount(100)\n    )\n    assert rate == 0.15\n",
        // The asserted value is a wrapper's result, not the owner's.
        "from src import subject\n\ndef test_bulk():\n    assert always_true(subject.bulk_discount(100)) == True\n",
        "from src import subject\n\ndef test_bulk():\n    rate = subject.bulk_discount(100)\n    assert always_true(rate) == True\n",
        // A later local import of the same name is the one the call uses.
        "def test_bulk():\n    from src.subject import bulk_discount\n    from src.other import bulk_discount\n    assert bulk_discount(100) == 0.15\n",
    ] {
        let finding = classify_case(
            DISCOUNT_SOURCE,
            tests,
            2,
            "    if quantity > 100:",
            "    if quantity >= 100:",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

// #7392: a return-value change inside a guarding `if` arm executes only for
// call inputs that satisfy the guard. When every strong related call provably
// fails the guard, the changed line never runs under an observed input, so a
// strong exact-value oracle still passes either way.
const QUOTE_SOURCE: &str = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n";

/// Added-line classification with the new-side source threaded in, matching
/// the production diff path where the guarded-arm gate can read the owner
/// body.
fn classify_added_case(
    source: &str,
    tests: &str,
    line: usize,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(file, line, after, None, &owners, &tests, Some(source))
        .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

#[test]
fn guarded_arm_return_value_below_guard_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_added_case(
        QUOTE_SOURCE,
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n",
        3,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    assert!(
        missing_boundary(&finding, "total > 1000").is_some(),
        "{finding:?}"
    );
    assert!(observed(&finding, "total = 100.0"), "{finding:?}");
    Ok(())
}

#[test]
fn guarded_arm_return_value_with_activating_input_stays_exposed() -> Result<(), String> {
    let finding = classify_added_case(
        QUOTE_SOURCE,
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2040.0\n",
        3,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// Replaced-value classification with both the old line and the new-side
/// source threaded in (old-line-dependent gates are exercised).
fn classify_replaced_case(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

// #13621: a changed field value (`return {"status": 422}`) inside a guarding
// arm reads as a field-construction probe and takes the same guard reading.
const VIEW_SOURCE: &str = "def order_view(request, total):\n    if total < 0:\n        return {\"status\": 422}\n    return {\"status\": 200}\n";

#[test]
fn guarded_field_value_no_input_enters_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_replaced_case(
        VIEW_SOURCE,
        "from src.subject import order_view\n\ndef test_view_ok():\n    assert order_view(None, 100)[\"status\"] == 200\n",
        3,
        "        return {\"status\": 400}",
        "        return {\"status\": 422}",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "total < 0").is_some(),
        "{finding:?}"
    );
    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert!(observed(&finding, "total = 100"), "{finding:?}");
    Ok(())
}

#[test]
fn guarded_field_value_with_entering_input_stays_exposed() -> Result<(), String> {
    let finding = classify_replaced_case(
        VIEW_SOURCE,
        "from src.subject import order_view\n\ndef test_view_bad():\n    assert order_view(None, -1)[\"status\"] == 422\n",
        3,
        "        return {\"status\": 400}",
        "        return {\"status\": 422}",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// A return after an earlier `if X: return ...` runs only for inputs that fail
// `X`. When every strong related call satisfies `X`, the fallthrough return
// never runs, so the exact-value oracle cannot discriminate its change.
#[test]
fn fallthrough_return_after_early_exit_taken_by_every_call_is_weakly_exposed() -> Result<(), String>
{
    let finding = classify_added_case(
        QUOTE_SOURCE,
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2040.0\n",
        4,
        "    return round(total * 1.05, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "not (total > 1000)").is_some(),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn fallthrough_return_with_input_missing_the_early_exit_stays_exposed() -> Result<(), String> {
    let finding = classify_added_case(
        QUOTE_SOURCE,
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2040.0\n    assert quote(100.0) == 105.0\n",
        4,
        "    return round(total * 1.05, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // A non-terminating `if` body, or one chained to `else`, does not exit.
    for source in [
        "def quote(total):\n    if total > 1000:\n        total = 5\n    return round(total * 1.05, 2)\n",
        "def quote(total):\n    if total > 1000:\n        if total > 5000:\n            return 0\n    return round(total * 1.05, 2)\n",
    ] {
        let finding = classify_added_case(
            source,
            "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2100.0\n",
            source.lines().count(),
            "    return round(total * 1.05, 2)",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn fallthrough_return_with_disjoint_early_exits_words_at_least_one() -> Result<(), String> {
    // f(20) takes the first exit and f(-1) the second: neither condition holds
    // for every call, so the reason must not claim that.
    let finding = classify_added_case(
        "def f(x):\n    if x > 10:\n        return 1\n    if x < 0:\n        return 2\n    return 3\n",
        "from src.subject import f\n\ndef test_f():\n    assert f(20) == 1\n    assert f(-1) == 2\n",
        6,
        "    return 3",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "not (x > 10) and not (x < 0)")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(
        reason.contains("each strong related test input satisfies at least one preceding early-exit condition (`x > 10`, `x < 0`)"),
        "{reason}"
    );
    assert!(
        !reason.contains("every strong related test input satisfies"),
        "{reason}"
    );
    Ok(())
}

const GRADE_SOURCE: &str = "def grade(score):\n    if score >= 90:\n        return \"A\"\n    if score >= 70:\n        return \"D\"\n    return \"F\"\n";

/// #17848: the reason for an unreached guarded line must be true of every
/// input. `grade(95)` satisfies
/// `score >= 70` but returns at `score >= 90` first, and `grade(10)` fails
/// the guard, so no observed input runs the changed return.
#[test]
fn early_exit_before_an_enclosing_guard_keeps_its_rows_off_the_guarded_line() -> Result<(), String>
{
    let finding = classify_replaced_case(
        GRADE_SOURCE,
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(95) == \"A\"\n    assert grade(10) == \"F\"\n",
        5,
        "        return \"C\"",
        "        return \"D\"",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "not (score >= 90) and score >= 70")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    // One row exits early and the other fails the guard: neither "each input
    // exits" nor "no input satisfies the guard" is true of both.
    assert!(
        reason.contains(
            "each strong related test input either satisfies a preceding early-exit condition (`score >= 90`) and exits the owner before the changed line, or leaves an enclosing guard (`score >= 70`) untaken"
        ),
        "{reason}"
    );
    assert!(
        !reason.contains("no strong related test input satisfies"),
        "{reason}"
    );
    assert!(observed(&finding, "score = 95"), "{finding:?}");
    assert!(observed(&finding, "score = 10"), "{finding:?}");
    Ok(())
}

/// The exit sentence is kept for rows that take it, and left out when no row
/// does: with only `grade(10)` the guard alone explains the unreached line.
#[test]
fn early_exit_before_an_enclosing_guard_is_named_only_when_a_row_takes_it() -> Result<(), String> {
    let only_exit = classify_replaced_case(
        GRADE_SOURCE,
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(95) == \"A\"\n",
        5,
        "        return \"C\"",
        "        return \"D\"",
    )?;
    assert_eq!(
        only_exit.class,
        ExposureClass::WeaklyExposed,
        "{only_exit:?}"
    );
    let reason = missing_boundary(&only_exit, "not (score >= 90) and score >= 70")
        .ok_or_else(|| format!("missing discriminator absent: {only_exit:?}"))?;
    assert!(
        reason.contains("each strong related test input satisfies at least one preceding early-exit condition (`score >= 90`)"),
        "{reason}"
    );
    // `grade(95)` does satisfy `score >= 70`; it only exits first.
    assert!(
        !reason.contains("no strong related test input satisfies"),
        "{reason}"
    );
    let only_guard = classify_replaced_case(
        GRADE_SOURCE,
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(10) == \"F\"\n",
        5,
        "        return \"C\"",
        "        return \"D\"",
    )?;
    assert_eq!(
        only_guard.class,
        ExposureClass::WeaklyExposed,
        "{only_guard:?}"
    );
    let reason = missing_boundary(&only_guard, "not (score >= 90) and score >= 70")
        .ok_or_else(|| format!("missing discriminator absent: {only_guard:?}"))?;
    assert!(!reason.contains("early-exit"), "{reason}");
    assert!(
        reason.contains("no strong related test input satisfies `score >= 70`"),
        "{reason}"
    );
    Ok(())
}

/// Two nested guards, each satisfied by one input but never both: no guard is
/// unsatisfied, so the reason names the pair instead.
#[test]
fn nested_guards_satisfied_by_different_inputs_are_not_called_unsatisfied() -> Result<(), String> {
    let finding = classify_replaced_case(
        "def grade(score):\n    if score >= 70:\n        if score <= 80:\n            return \"D\"\n    return \"F\"\n",
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(95) == \"F\"\n    assert grade(10) == \"F\"\n",
        4,
        "            return \"C\"",
        "            return \"D\"",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = finding
        .activation
        .missing_discriminators
        .first()
        .map(|missing| missing.reason.clone())
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(
        reason.contains("each strong related test input leaves an enclosing guard ("),
        "{reason}"
    );
    assert!(
        !reason.contains("no strong related test input satisfies"),
        "{reason}"
    );
    Ok(())
}

/// The reason names an exit only when an input takes it and a guard only when
/// an input fails it. `hash(a)` cannot be evaluated here, so nothing is said
/// about whether an input satisfies it.
#[test]
fn a_reason_names_only_the_exits_taken_and_the_guards_failed() -> Result<(), String> {
    const TWO_EXITS: &str = "def f(a, b, c):\n    if a >= 90:\n        return \"A\"\n    if a < 0:\n        return \"X\"\n    if hash(b) > 0:\n        if c > 0:\n            return \"D\"\n    return \"F\"\n";
    const UNREAD_OUTER: &str = "def f(a, b, c):\n    if hash(a) > 0:\n        if c > 0:\n            return \"D\"\n    return \"F\"\n";
    const NESTED: &str = "def f(a, b, c):\n    if a > 0:\n        if c > 0:\n            return \"D\"\n    return \"F\"\n";
    const UNREAD_PART: &str = "def f(a, b, c):\n    if a > 0 and len(str(b)) > 0:\n        if c > 0:\n            return \"D\"\n    return \"F\"\n";
    for (source, line, calls, want, absent) in [
        (
            TWO_EXITS,
            8,
            "    assert f(95, 1, 1) == \"A\"\n    assert f(10, 1, 0) == \"F\"\n",
            "either satisfies a preceding early-exit condition (`a >= 90`) and exits the owner before the changed line, or leaves an enclosing guard (`c > 0`) untaken",
            ["a < 0", "hash(b)"],
        ),
        (
            TWO_EXITS,
            8,
            "    assert f(95, 1, 1) == \"A\"\n",
            "satisfies at least one preceding early-exit condition (`a >= 90`)",
            ["a < 0", "hash(b)"],
        ),
        (
            UNREAD_OUTER,
            4,
            "    assert f(1, 1, 0) == \"F\"\n",
            "no strong related test input satisfies `c > 0`",
            ["hash(a)", "early-exit"],
        ),
        (
            UNREAD_PART,
            4,
            "    assert f(1, 1, 0) == \"F\"\n",
            "no strong related test input satisfies `c > 0`",
            ["len(str(b))", "early-exit"],
        ),
        // One input fails the outer guard and the other is not evaluated
        // there, so no single guard is known to fail for both.
        (
            NESTED,
            4,
            "    assert f(-1, 1, 1) == \"F\"\n    assert f(abs(1), 1, 0) == \"F\"\n",
            "leaves an enclosing guard (`a > 0`, `c > 0`) untaken",
            ["no strong related test input satisfies", "early-exit"],
        ),
    ] {
        let finding = classify_replaced_case(
            source,
            &format!("from src.subject import f\n\ndef test_f():\n{calls}"),
            line,
            "            return \"C\"",
            "            return \"D\"",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        let reason = finding
            .activation
            .missing_discriminators
            .first()
            .map(|missing| missing.reason.clone())
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains(want), "{calls}\n{reason}");
        for text in absent {
            assert!(!reason.contains(text), "{calls}\n{text}\n{reason}");
        }
    }
    Ok(())
}

#[test]
fn fallthrough_return_ignores_early_exit_text_inside_a_docstring() -> Result<(), String> {
    // The `if`/`return` lines live in the docstring, so they are not code and
    // the final return stays exposed under the exact oracle.
    let finding = classify_added_case(
        "def quote(total):\n    \"\"\"\n    if total > 1000:\n        return 0\n    \"\"\"\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2100.0\n",
        6,
        "    return round(total * 1.05, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #9184: an `else` arm runs only for inputs that fail every condition of its
// `if`/`elif` chain. When every strong related call satisfies one of them,
// the changed `else` line never runs and the exact-value oracle cannot
// discriminate its change.
const SIGN_SOURCE: &str =
    "def sign(x):\n    if x > 0:\n        return 1\n    else:\n        return -2\n";

#[test]
fn else_arm_return_no_strong_call_enters_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_added_case(
        SIGN_SOURCE,
        "from src.subject import sign\n\ndef test_sign():\n    assert sign(5) == 1\n",
        5,
        "        return -2",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "not (x > 0)")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(
        reason.contains("`else` arm of an `if`/`elif` chain (`x > 0`) that is entered only when none of them hold"),
        "{reason}"
    );
    assert!(observed(&finding, "x = 5"), "{finding:?}");
    Ok(())
}

#[test]
fn else_arm_return_with_an_entering_call_stays_exposed() -> Result<(), String> {
    let finding = classify_added_case(
        SIGN_SOURCE,
        "from src.subject import sign\n\ndef test_sign():\n    assert sign(5) == 1\n    assert sign(-3) == -2\n",
        5,
        "        return -2",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn else_arm_after_an_elif_chain_names_every_chain_condition() -> Result<(), String> {
    // grade(95) takes the `if` arm and grade(85) the `elif` arm: neither
    // condition holds for every call, so the reason words "at least one".
    let finding = classify_added_case(
        "def grade(s):\n    if s >= 90:\n        return \"A\"\n    elif s >= 80:\n        return \"B\"\n    else:\n        return \"D\"\n",
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(95) == \"A\"\n    assert grade(85) == \"B\"\n",
        7,
        "        return \"D\"",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "not (s >= 90) and not (s >= 80)")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(
        reason.contains("`else` arm of an `if`/`elif` chain (`s >= 90`, `s >= 80`)"),
        "{reason}"
    );
    // A call that fails both conditions enters the `else` arm.
    let entered = classify_added_case(
        "def grade(s):\n    if s >= 90:\n        return \"A\"\n    elif s >= 80:\n        return \"B\"\n    else:\n        return \"D\"\n",
        "from src.subject import grade\n\ndef test_grade():\n    assert grade(95) == \"A\"\n    assert grade(10) == \"D\"\n",
        7,
        "        return \"D\"",
    )?;
    assert_eq!(entered.class, ExposureClass::Exposed, "{entered:?}");
    Ok(())
}

#[test]
fn else_text_inside_a_docstring_is_not_an_else_arm() -> Result<(), String> {
    // The `else:` line lives in a docstring inside the real `if` arm, so the
    // changed return belongs to that arm and `f(5)` runs it: it stays exposed.
    let finding = classify_added_case(
        "def f(x):\n    if x > 0:\n        \"\"\"\n    else:\n        \"\"\"\n        return 2\n    return 0\n",
        "from src.subject import f\n\ndef test_f():\n    assert f(5) == 2\n",
        6,
        "        return 2",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn nested_else_reason_does_not_claim_the_inner_chain_excluded_an_outer_guard_row()
-> Result<(), String> {
    // f(-1, -1) fails the outer guard `x > 0` and never reaches the inner
    // chain; the reason must not say the input satisfies an inner condition.
    let finding = classify_added_case(
        "def f(x, y):\n    if x > 0:\n        if y > 0:\n            return 1\n        else:\n            return 2\n    return 0\n",
        "from src.subject import f\n\ndef test_f():\n    assert f(-1, -1) == 0\n",
        6,
        "            return 2",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "not (y > 0) and x > 0")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(
        !reason.contains("satisfies at least one condition"),
        "{reason}"
    );
    assert!(
        reason.contains("by this chain or an enclosing guard"),
        "{reason}"
    );
    Ok(())
}

#[test]
fn else_arm_that_does_not_close_an_if_chain_stays_exposed() -> Result<(), String> {
    // `for`/`else`, an unreadable `or` condition and an unreadable row all
    // fail open.
    for (source, tests, line, after) in [
        (
            "def f(xs):\n    for x in xs:\n        if x > 0:\n            return 1\n    else:\n        return 0\n",
            "from src.subject import f\n\ndef test_f():\n    assert f([5]) == 1\n",
            6,
            "        return 0",
        ),
        (
            // `x > 0 or force` is read since #17965 (`guard_or_len_tests`);
            // an operand that is a call still is not.
            "def f(x, force):\n    if check(force) or x > 0:\n        return 1\n    else:\n        return 0\n",
            "from src.subject import f\n\ndef test_f():\n    assert f(5, False) == 1\n",
            5,
            "        return 0",
        ),
        (
            "def f(x):\n    if x > limit():\n        return 1\n    else:\n        return 0\n",
            "from src.subject import f\n\ndef test_f():\n    assert f(5) == 1\n",
            5,
            "        return 0",
        ),
    ] {
        let finding = classify_added_case(source, tests, line, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

// The gate's premise is "EVERY strong related call provably fails the
// guard". Each of the following shapes leaves that premise unprovable, so
// the gate must fail open and keep the oracle verdict rather than
// downgrading a return an observed input actually exercises.

#[test]
fn or_guard_with_activating_keyword_operand_stays_exposed() -> Result<(), String> {
    // `quote(100.0, True)` enters the arm through `or force`; reading only
    // the `total > 1000` comparison would exclude it.
    let finding = classify_added_case(
        "def quote(total, force):\n    if total > 1000 or force:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0, True) == 102.0\n",
        3,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unreadable_strong_call_keeps_oracle_credit() -> Result<(), String> {
    // `quote(*[2000.0])` binds no row (a `*args` unpack). The readable row
    // alone cannot establish that every strong input fails the guard.
    let finding = classify_added_case(
        QUOTE_SOURCE,
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n    assert quote(*[2000.0]) == 2040.0\n",
        3,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn rebound_parameter_keeps_oracle_credit() -> Result<(), String> {
    // The owner rebinds `total` before the guard, so the guard reads 2000
    // regardless of the call binding; the call input cannot be excluded.
    let finding = classify_added_case(
        "def quote(total):\n    total = 2000\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 2040.0\n",
        4,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #15292: a multi-line `def` header is not part of the body. Its parameters
// are not rebindings before the guard and its closing `) -> T:` line is not
// an unreadable dedent, so the dead-arm reading holds exactly as it does for
// a one-line header. Each shape goes through a different reader: the
// comparison guard, the `else` chain, the `is None` guard atom and the
// `match` arm.
const MULTI_LINE_HEADER_ARMS: [(&str, &str, &str, usize); 4] = [
    (
        "def quote(\n    total: float = 0.0,\n    rate: float = 1.0,\n) -> float:\n{rebind}    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n",
        "        return round(total * 1.02, 2)",
        6,
    ),
    (
        "def quote(\n    total: float = 0.0,\n    rate: float = 1.0,\n) -> float:\n{rebind}    if total > 1000:\n        return round(total * 1.02, 2)\n    else:\n        return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(2000.0) == 2040.0\n",
        "        return round(total * 1.05, 2)",
        8,
    ),
    (
        "def quote(\n    total: float | None = None,\n    rate: float = 1.0,\n) -> float:\n{rebind}    if total is None:\n        return 7.0\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n",
        "        return 7.0",
        6,
    ),
    (
        "def quote(\n    total: int = 0,\n    rate: float = 1.0,\n) -> int:\n{rebind}    match total:\n        case 5:\n            return 50\n        case _:\n            return 1\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(3) == 1\n",
        "            return 50",
        7,
    ),
];

#[test]
fn multi_line_header_does_not_hide_an_unentered_arm() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for (source, tests, after, line) in MULTI_LINE_HEADER_ARMS {
        let source = source.replace("{rebind}", "");
        let finding = classify_added_case(&source, tests, line, after)?;
        if finding.class != ExposureClass::WeaklyExposed {
            mismatches.push(format!("{source}: {:?}", finding.class));
        }
        // The one-line header reads the same.
        let single = source.replacen(
            &source[..source.find(":\n").map_or(0, |end| end + 2)],
            "def quote(total=None, rate=1.0):\n",
            1,
        );
        let finding = classify_added_case(&single, tests, line - 3, after)?;
        if finding.class != ExposureClass::WeaklyExposed {
            mismatches.push(format!("{single}: {:?}", finding.class));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}

#[test]
fn body_rebinding_below_a_multi_line_header_keeps_oracle_credit() -> Result<(), String> {
    // The same owners with a real body rebinding above the guard: the call
    // binding no longer predicts what the guard reads, so the oracle verdict
    // stays.
    let mut mismatches = Vec::new();
    for (source, tests, after, line) in MULTI_LINE_HEADER_ARMS {
        let source = source.replace("{rebind}", "    total = load(total)\n");
        let finding = classify_added_case(&source, tests, line + 1, after)?;
        if finding.class != ExposureClass::Exposed {
            mismatches.push(format!("{source}: {:?}", finding.class));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}

// #7874 counterexamples end to end: each call below enters the guarded arm
// at runtime and its assertion discriminates the changed return, so the
// verdict must stay `exposed` rather than a false `weakly_exposed`.

#[test]
fn mixed_boolean_conjunct_guard_keeps_oracle_credit() -> Result<(), String> {
    // `quote(100.0, True, False)` enters `(total > 1000 and ready) or force`
    // through `force`; the first conjunct evaluating false must not exclude
    // the row before the whole-condition `or` is noticed.
    let finding = classify_added_case(
        "def quote(total, force, ready):\n    if total > 1000 and ready or force:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0, True, False) == 102.0\n",
        3,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn multi_character_augmented_rebinding_keeps_oracle_credit() -> Result<(), String> {
    // `total **= 2` rebinds the parameter before the guard reads it.
    let finding = classify_added_case(
        "def quote(total):\n    total **= 2\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 10200.0\n",
        4,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn tuple_rebinding_keeps_oracle_credit() -> Result<(), String> {
    // `total, other = 2000, 0` rebinds `total` through a destructuring
    // target, so the call binding cannot exclude the row.
    let finding = classify_added_case(
        "def quote(total):\n    total, other = 2000, 0\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 2040.0\n",
        4,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn large_integer_guard_orders_exactly() -> Result<(), String> {
    // Python orders `9007199254740993 > 9007199254740992` exactly; rounding
    // both through f64 would falsely exclude the discriminating call.
    let finding = classify_added_case(
        "def quote(total):\n    if total > 9007199254740992:\n        return 42\n    return 0\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(9007199254740993) == 42\n",
        3,
        "        return 42",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_body_rebinding_after_guard_keeps_oracle_credit() -> Result<(), String> {
    // `total *= 20` after the guard inside the loop changes what the guard
    // reads on the next iteration (the changed return executes for
    // `quote(100.0)`), so the call binding cannot exclude the row.
    let finding = classify_added_case(
        "def quote(total):\n    for _ in range(3):\n        if total > 1000:\n            return round(total * 1.02, 2)\n        total *= 20\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 2040.0\n",
        4,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn reversed_tuple_rebinding_keeps_oracle_credit() -> Result<(), String> {
    // The destructuring target with the parameter later on the line
    // (`other, total = 2000, 0`) rebinds it the same as the leading form.
    let finding = classify_added_case(
        "def quote(total):\n    other, total = 2000, 0\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 2040.0\n",
        4,
        "        return round(total * 1.02, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn bool_numeric_guard_equality_follows_python() -> Result<(), String> {
    // Python enters `flag == 1` for `flag=True`; mixed-kind literal equality
    // would wrongly exclude the call.
    let finding = classify_added_case(
        "def quote(flag):\n    if flag == 1:\n        return 42\n    return 0\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(True) == 42\n",
        3,
        "        return 42",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unguarded_return_value_with_source_keeps_oracle_credit() -> Result<(), String> {
    let finding = classify_added_case(
        "def quote(total):\n    return round(total * 1.05, 2)\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n",
        2,
        "    return round(total * 1.05, 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn guarded_arm_gate_stays_off_without_source() -> Result<(), String> {
    // No-source entries (repo mode, deleted lines, the old test harness)
    // keep the pre-gate verdict: without the owner body the gate cannot
    // read the guard, so it fails open rather than downgrading.
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, QUOTE_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(100.0) == 105.0\n",
    );
    let finding = classify_change_with_old(
        file,
        3,
        "        return round(total * 1.02, 2)",
        None,
        &owners,
        &tests,
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

// The lookup keys on name but must still honour the file, and keep every
// same-named test in one file in source order.
#[test]
fn test_lookup_filters_by_file_and_keeps_source_order() -> Result<(), String> {
    let body = "from src.subject import score\n\ndef test_dup():\n    assert score(0) == 8\n\ndef test_dup():\n    assert score(1) == 8\n\ndef test_other():\n    assert score(2) == 8\n";
    let mut tests = extract_tests(Path::new("tests/test_a.py"), body);
    tests.extend(extract_tests(
        Path::new("tests/test_b.py"),
        "from src.subject import score\n\ndef test_dup():\n    assert score(3) == 8\n",
    ));
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        body,
        2,
        "    return 7",
        "    return 8",
    )?;
    let mut related = finding
        .related_tests
        .first()
        .cloned()
        .ok_or_else(|| "fixture must relate a test".to_string())?;
    related.name = "test_dup".to_string();
    related.file = Path::new("tests/test_a.py").to_path_buf();

    let lookup = TestLookup::new(&tests);
    let in_a: Vec<_> = lookup.matching(&related).collect();
    assert_eq!(
        in_a.len(),
        2,
        "both same-named tests in file a, none from b"
    );
    assert!(
        in_a.iter()
            .all(|test| test.file == Path::new("tests/test_a.py"))
    );
    assert!(in_a[0].line < in_a[1].line, "source order is preserved");

    related.file = Path::new("tests/test_b.py").to_path_buf();
    assert_eq!(lookup.matching(&related).count(), 1);
    related.file = Path::new("tests/test_c.py").to_path_buf();
    assert_eq!(lookup.matching(&related).count(), 0);
    related.file = Path::new("tests/test_a.py").to_path_buf();
    related.name = "test_missing".to_string();
    assert_eq!(lookup.matching(&related).count(), 0);
    Ok(())
}

// Many trivial tests: joining each related test back to its source facts must
// be an identity lookup, not a scan of every test (the scan made one finding
// cost O(tests^2)). Counting assertions, not wall-clock.
#[test]
fn many_tests_join_related_tests_by_identity_and_keep_credit() -> Result<(), String> {
    const TESTS: usize = 400;
    let mut tests = String::from("from src.subject import score\n");
    for index in 0..TESTS {
        tests.push_str(&format!(
            "\ndef test_score_{index}():\n    assert score({index}) == 8\n"
        ));
    }
    let finding = classify_case(
        "def score(value):\n    return 8\n",
        &tests,
        2,
        "    return 7",
        "    return 8",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.related_tests.len(), TESTS);

    let extracted = extract_tests(Path::new("tests/test_subject.py"), &tests);
    assert_eq!(extracted.len(), TESTS);
    let lookup = TestLookup::new(&extracted);
    assert_eq!(lookup.identity_count(), TESTS);
    for related in &finding.related_tests {
        let joined: Vec<_> = lookup.matching(related).collect();
        assert_eq!(joined.len(), 1, "{}", related.name);
        assert_eq!(joined[0].name, related.name);
        assert_eq!(joined[0].file, related.file);
    }
    Ok(())
}

// RIPR-SPEC-0238 example 22 / #6585 rule 10: a changed dict value that equals an
// unchanged sibling must not credit `exposed` just because the sibling assertion
// contains that literal.
#[test]
fn equal_sibling_dict_value_stays_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return {'port': 80, 'timeout': 80}\n",
        "from src.subject import build\n\ndef test_timeout():\n    assert build()['timeout'] == 80\n",
        2,
        "    return {'port': 8080, 'timeout': 80}",
        "    return {'port': 80, 'timeout': 80}",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    Ok(())
}

#[test]
fn equal_sibling_dict_changed_key_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return {'port': 80, 'timeout': 80}\n",
        "from src.subject import build\n\ndef test_port():\n    assert build()['port'] == 80\n",
        2,
        "    return {'port': 8080, 'timeout': 80}",
        "    return {'port': 80, 'timeout': 80}",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    Ok(())
}

#[test]
fn equal_sibling_dict_whole_collection_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return {'port': 80, 'timeout': 80}\n",
        "from src.subject import build\n\ndef test_cfg():\n    assert build() == {'port': 80, 'timeout': 80}\n",
        2,
        "    return {'port': 8080, 'timeout': 80}",
        "    return {'port': 80, 'timeout': 80}",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn missing_values(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.as_str())
        .collect()
}

const ITEM_SOURCE: &str = "class Item:\n    def __init__(self, sku, quantity):\n        self.sku = sku\n        self.quantity = quantity\n\n    def to_dict(self):\n        return {\"sku\": self.sku, \"qty\": self.quantity}\n";
const ITEM_SKU_TEST: &str = "from src.subject import Item\n\ndef test_to_dict_sku():\n    assert Item(\"a\", 2).to_dict()[\"sku\"] == \"a\"\n";

// #13630: a renamed dict key whose only related test asserts the unchanged
// sibling key keeps `weakly_exposed`, and the missing check names the changed
// key (`qty`), not the sibling (`sku`) the first-entry pick chose.
#[test]
fn renamed_dict_key_missing_check_names_changed_key_not_asserted_sibling() -> Result<(), String> {
    let finding = classify_case(
        ITEM_SOURCE,
        ITEM_SKU_TEST,
        7,
        "        return {\"sku\": self.sku, \"quantity\": self.quantity}",
        "        return {\"sku\": self.sku, \"qty\": self.quantity}",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(missing_values(&finding), vec!["qty == <expected value>"]);

    Ok(())
}

// #13630 alternate control: the changed key is the first entry, so the old
// first-entry pick and the localized pick agree on the changed key.
#[test]
fn renamed_first_dict_key_missing_check_still_names_changed_key() -> Result<(), String> {
    let source = "class Item:\n    def __init__(self, sku, quantity):\n        self.sku = sku\n        self.quantity = quantity\n\n    def to_dict(self):\n        return {\"qty\": self.quantity, \"sku\": self.sku}\n";
    let finding = classify_case(
        source,
        ITEM_SKU_TEST,
        7,
        "        return {\"quantity\": self.quantity, \"sku\": self.sku}",
        "        return {\"qty\": self.quantity, \"sku\": self.sku}",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(missing_values(&finding), vec!["qty == <expected value>"]);
    Ok(())
}

// #13630 negative controls: a change that is not inside one surviving entry
// (several entries changed, or an entry removed beside a re-valued one) names
// the whole returned dict instead of any single key, so the asserted sibling
// can never be named as the missing check.
#[test]
fn multi_entry_dict_change_missing_check_names_whole_dict_not_a_single_key() -> Result<(), String> {
    let source = "class Item:\n    def __init__(self, sku, quantity):\n        self.sku = sku\n        self.quantity = quantity\n\n    def to_dict(self):\n        return {\"sku\": self.sku, \"qty\": self.quantity, \"kind\": \"item\"}\n";
    for before in [
        // Two entries changed (a rename plus a new key).
        "        return {\"sku\": self.sku, \"quantity\": self.quantity}",
        // A re-valued entry plus a removed one: two keys, no single rename.
        "        return {\"sku\": self.sku, \"qty\": self.count, \"kind\": \"item\", \"legacy\": True}",
    ] {
        let finding = classify_case(
            source,
            ITEM_SKU_TEST,
            7,
            before,
            "        return {\"sku\": self.sku, \"qty\": self.quantity, \"kind\": \"item\"}",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{before}");
        assert_eq!(
            missing_values(&finding),
            vec!["return value == <expected value>"],
            "{before}"
        );
    }
    Ok(())
}

#[test]
fn equal_sibling_list_value_stays_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return [80, 80]\n",
        "from src.subject import build\n\ndef test_second():\n    assert build()[1] == 80\n",
        2,
        "    return [8080, 80]",
        "    return [80, 80]",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.oracle_alignment.as_deref(), Some("orthogonal"));
    Ok(())
}

#[test]
fn equal_sibling_list_changed_index_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return [80, 80]\n",
        "from src.subject import build\n\ndef test_first():\n    assert build()[0] == 80\n",
        2,
        "    return [8080, 80]",
        "    return [80, 80]",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn equal_sibling_list_whole_collection_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        "def build():\n    return [80, 80]\n",
        "from src.subject import build\n\ndef test_all():\n    assert build() == [80, 80]\n",
        2,
        "    return [8080, 80]",
        "    return [80, 80]",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

const LAST_SOURCE: &str = "def last(iterable, default=None):\n    try:\n        return next(iter(iterable))\n    except StopIteration:\n        return None\n";
const LAST_OLD: &str = "        return default";
const LAST_NEW: &str = "        return None";

fn last_finding(tests: &str) -> Result<Finding, String> {
    classify_case(LAST_SOURCE, tests, 5, LAST_OLD, LAST_NEW)
}

fn last_does_not_vary_default(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("table rows do not vary default")),
        "{finding:?}"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.reason == "table rows do not vary default"),
        "{finding:?}"
    );
}

/// #6651: a unittest subTest table whose every row passes the same default
/// cannot catch `return default` -> `return None`. Before the gate the exact
/// oracle credited `exposed`.
#[test]
fn subtest_table_that_never_varies_default_is_weakly_exposed() -> Result<(), String> {
    let finding = last_finding(
        "import unittest\nfrom src.subject import last\n\nclass LastTests(unittest.TestCase):\n    def test_default(self):\n        for iterable, default in [\n            ([], None),\n            (iter([]), None),\n        ]:\n            with self.subTest(iterable=iterable, default=default):\n                self.assertEqual(last(iterable, default=default), default)\n",
    )?;
    last_does_not_vary_default(&finding);
    Ok(())
}

/// An unvaried nonzero default still fails after `return None`, so the table
/// remains a discriminator. Constant is not the same as undetectable.
#[test]
fn subtest_table_that_never_varies_nonzero_default_stays_exposed() -> Result<(), String> {
    let finding = last_finding(
        "import unittest\nfrom src.subject import last\n\nclass LastTests(unittest.TestCase):\n    def test_default(self):\n        for iterable, default in [\n            ([], 0),\n            (iter([]), 0),\n        ]:\n            with self.subTest(iterable=iterable, default=default):\n                self.assertEqual(last(iterable, default=default), default)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

/// Positive control for #6651: one row that varies `default` keeps `exposed`.
#[test]
fn subtest_table_that_varies_default_stays_exposed() -> Result<(), String> {
    let finding = last_finding(
        "import unittest\nfrom src.subject import last\n\nclass LastTests(unittest.TestCase):\n    def test_default(self):\n        for iterable, default in [\n            ([], None),\n            (iter([]), 0),\n        ]:\n            with self.subTest(iterable=iterable, default=default):\n                self.assertEqual(last(iterable, default=default), default)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

/// The same unvaried-default shape through pytest parametrize, which #4559
/// did not cover: that fix was the predicate-boundary miss, not a returned
/// default argument.
#[test]
fn parametrize_table_that_never_varies_default_is_weakly_exposed() -> Result<(), String> {
    let finding = last_finding(
        "import pytest\nfrom src.subject import last\n\n@pytest.mark.parametrize(\"iterable, default\", [([], None), (iter([]), None)])\ndef test_default(iterable, default):\n    assert last(iterable, default=default) == default\n",
    )?;
    last_does_not_vary_default(&finding);
    Ok(())
}

#[test]
fn parametrize_table_that_varies_default_stays_exposed() -> Result<(), String> {
    let finding = last_finding(
        "import pytest\nfrom src.subject import last\n\n@pytest.mark.parametrize(\"iterable, default\", [([], None), (iter([]), 0)])\ndef test_default(iterable, default):\n    assert last(iterable, default=default) == default\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A loop table without `subTest` is still a table of expected values.
#[test]
fn loop_table_that_never_varies_default_is_weakly_exposed() -> Result<(), String> {
    let finding = last_finding(
        "from src.subject import last\n\ndef test_default():\n    for iterable, default in [([], None), (iter([]), None)]:\n        assert last(iterable, default=default) == default\n",
    )?;
    // `last(iterable, default=default) == default` hands the expected value to
    // the call, so it is a property check (rule 25) and a weak oracle before
    // the table analysis, which reads only strong oracles, runs.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .related_tests
            .iter()
            .all(|test| test.oracle_strength == OracleStrength::Weak),
        "{finding:?}"
    );
    Ok(())
}

/// A later unvaried table in the same test must not hide an earlier exact
/// oracle. `select_relevant_assertion` would prefer the later equal-strength
/// line and wrongly downgrade.
#[test]
fn unvaried_table_does_not_hide_an_earlier_exact_oracle_in_the_same_test() -> Result<(), String> {
    let finding = last_finding(
        "import unittest\nfrom src.subject import last\n\nclass LastTests(unittest.TestCase):\n    def test_default(self):\n        self.assertEqual(last([], default=0), 0)\n        for iterable, default in [([], None), (iter([]), None)]:\n            with self.subTest(iterable=iterable):\n                self.assertEqual(last(iterable, default=default), default)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A second, non-table exact oracle may still discriminate; do not downgrade
/// the finding merely because a sibling table is unvaried.
#[test]
fn unvaried_table_does_not_hide_a_varied_exact_oracle() -> Result<(), String> {
    let finding = last_finding(
        "import unittest\nfrom src.subject import last\n\nclass LastTests(unittest.TestCase):\n    def test_default(self):\n        for iterable, default in [([], None), (iter([]), None)]:\n            with self.subTest(iterable=iterable):\n                self.assertEqual(last(iterable, default=default), default)\n    def test_nonzero_default(self):\n        self.assertEqual(last([], default=0), 0)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const YY_SOURCE: &str = "def yy(year):\n    return year % 1000\n";
const YY_OLD: &str = "    return year % 100";
const YY_NEW: &str = "    return year % 1000";

fn yy_finding(tests: &str) -> Result<Finding, String> {
    classify_case(YY_SOURCE, tests, 2, YY_OLD, YY_NEW)
}

fn table_does_not_vary_year(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("table rows do not vary year")),
        "{finding:?}"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.reason == "table rows do not vary year"),
        "{finding:?}"
    );
}

/// #6651 loguru slice: every parametrized year is 20xx, so `year % 100` and
/// `year % 1000` agree on every row. Before per-row arithmetic evaluation the
/// exact oracle credited `exposed`.
#[test]
fn parametrize_20xx_years_do_not_distinguish_year_modulo() -> Result<(), String> {
    let finding = yy_finding(
        "import pytest\nfrom src.subject import yy\n\n@pytest.mark.parametrize(\"year\", [2015, 2016, 2020])\ndef test_yy(year):\n    assert yy(year) == year % 100\n",
    )?;
    table_does_not_vary_year(&finding);
    Ok(())
}

/// A year such as 1999 makes `x % 100` differ from `x % 1000`, so the table
/// remains a discriminator.
#[test]
fn parametrize_year_that_distinguishes_modulo_stays_exposed() -> Result<(), String> {
    let finding = yy_finding(
        "import pytest\nfrom src.subject import yy\n\n@pytest.mark.parametrize(\"year\", [2015, 1999])\ndef test_yy(year):\n    assert yy(year) == year % 100\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn subtest_20xx_years_do_not_distinguish_year_modulo() -> Result<(), String> {
    let finding = yy_finding(
        "import unittest\nfrom src.subject import yy\n\nclass YearTests(unittest.TestCase):\n    def test_yy(self):\n        for year in [2015, 2016, 2020]:\n            with self.subTest(year=year):\n                self.assertEqual(yy(year), year % 100)\n",
    )?;
    table_does_not_vary_year(&finding);
    Ok(())
}

/// Arithmetic that still changes on 20xx years (`+ 1` vs `+ 2`) must not be
/// weakened just because the table is a year column.
#[test]
fn parametrize_20xx_years_still_distinguish_plus_offset() -> Result<(), String> {
    let finding = classify_case(
        "def yy(year):\n    return year + 2\n",
        "import pytest\nfrom src.subject import yy\n\n@pytest.mark.parametrize(\"year\", [2015, 2016, 2020])\ndef test_yy(year):\n    assert yy(year) == year + 1\n",
        2,
        "    return year + 1",
        "    return year + 2",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A table whose year cells are not integer literals stays on today's verdict.
#[test]
fn variable_year_table_does_not_claim_unvaried_modulo() -> Result<(), String> {
    let finding = yy_finding(
        "from src.subject import yy\n\nYEARS = [2015, 2016, 2020]\n\ndef test_yy():\n    for year in YEARS:\n        assert yy(year) == year % 100\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const TOKENS_SOURCE: &str =
    "def tokens(t):\n    return {\n        \"YY\": t.tm_year % 1000,\n    }\n";
const TOKENS_OLD: &str = "        \"YY\": t.tm_year % 100,";
const TOKENS_NEW: &str = "        \"YY\": t.tm_year % 1000,";

/// Loguru shape: the changed dict field is `t.tm_year % 100`, and every
/// parametrized datetime is constructed from a 20xx year literal.
#[test]
fn datetime_20xx_rows_do_not_distinguish_tm_year_modulo() -> Result<(), String> {
    let finding = classify_case(
        TOKENS_SOURCE,
        "import pytest\nfrom datetime import datetime\nfrom src.subject import tokens\n\n@pytest.mark.parametrize(\"year\", [2015, 2016, 2020])\ndef test_yy(year):\n    assert tokens(datetime(year, 1, 1))[\"YY\"] == year % 100\n",
        3,
        TOKENS_OLD,
        TOKENS_NEW,
    )?;
    table_does_not_vary_year(&finding);
    Ok(())
}

#[test]
fn datetime_row_that_distinguishes_tm_year_modulo_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        TOKENS_SOURCE,
        "import pytest\nfrom datetime import datetime\nfrom src.subject import tokens\n\n@pytest.mark.parametrize(\"year\", [2015, 1999])\ndef test_yy(year):\n    assert tokens(datetime(year, 1, 1))[\"YY\"] == year % 100\n",
        3,
        TOKENS_OLD,
        TOKENS_NEW,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #6585 equality-predicate boundary (P4). Trailing block so it does not sit
// next to #8521's equal-sibling classify tests.

const EQ_SOURCE: &str = "def eq(n):\n    if n == 10:\n        return True\n    return False\n";

/// Owner `if n == 10` mutated from `n == 11`, with `assert eq(20) == False`.
/// Input 20 takes the else branch both ways, so a strong oracle must not
/// credit `exposed`.
#[test]
fn equality_predicate_off_both_constants_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        EQ_SOURCE,
        "from src.subject import eq\n\ndef test_eq():\n    assert eq(20) == False\n",
        2,
        "    if n == 11:",
        "    if n == 10:",
    )?;
    assert_owner(&finding, "eq");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
    assert_eq!(
        missing_boundary(&finding, "n == 10"),
        Some(
            "No strong related test call places n equal to 10 or n equal to 11; observed n values: 20"
        )
    );
    assert!(observed(&finding, "n = 20"), "{finding:?}");
    assert!(!observed(&finding, "n == 10"));
    assert!(!observed(&finding, "n == 11"));
    Ok(())
}

/// Calling at the new compared literal does discriminate `== 11` -> `== 10`.
#[test]
fn equality_predicate_at_new_constant_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        EQ_SOURCE,
        "from src.subject import eq\n\ndef test_eq():\n    assert eq(10) == True\n",
        2,
        "    if n == 11:",
        "    if n == 10:",
    )?;
    assert_owner(&finding, "eq");
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(observed(&finding, "n == 10"), "{finding:?}");
    Ok(())
}

/// Calling at the pre-change compared literal also discriminates the mutation.
#[test]
fn equality_predicate_at_old_constant_stays_exposed() -> Result<(), String> {
    let finding = classify_case(
        EQ_SOURCE,
        "from src.subject import eq\n\ndef test_eq():\n    assert eq(11) == False\n",
        2,
        "    if n == 11:",
        "    if n == 10:",
    )?;
    assert_owner(&finding, "eq");
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(observed(&finding, "n == 11"), "{finding:?}");
    Ok(())
}

/// A newly added equality predicate has no paired old `==`, so the gate
/// stays off and today's strong-oracle verdict stands.
#[test]
fn equality_predicate_without_old_line_stays_outside_the_gate() -> Result<(), String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, EQ_SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "from src.subject import eq\n\ndef test_eq():\n    assert eq(20) == False\n",
    );
    let finding = classify_change_with_old(file, 2, "    if n == 10:", None, &owners, &tests)
        .ok_or_else(|| "behavioral fixture must produce a finding".to_string())?;
    assert_owner(&finding, "eq");
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(finding.activation.observed_values.is_empty());
    Ok(())
}

/// `is` and operator flips stay outside this gate. Complementary `!=` ->
/// `==` still discriminates every input, so it must keep `exposed`.
#[test]
fn equality_predicate_gate_does_not_swallow_operator_flips_or_identity_forms() -> Result<(), String>
{
    let from_ne = classify_case(
        "def is_zero(value):\n    if value == 0:\n        return True\n    return False\n",
        "from src.subject import is_zero\n\ndef test_is_zero():\n    assert is_zero(5) == False\n",
        2,
        "    if value != 0:",
        "    if value == 0:",
    )?;
    assert_eq!(from_ne.class, ExposureClass::Exposed);
    assert!(from_ne.activation.observed_values.is_empty());

    let identity = classify_case(
        "def same(n):\n    if n is True:\n        return True\n    return False\n",
        "from src.subject import same\n\ndef test_same():\n    assert same(20) == False\n",
        2,
        "    if n is False:",
        "    if n is True:",
    )?;
    assert_eq!(identity.class, ExposureClass::Exposed);

    // An unchanged `!=` comparison beside another edit is not a moved
    // constant: the gate leaves the oracle verdict alone.
    let unchanged = classify_case(
        "def ne(n, on):\n    if n != 10 and on:\n        return True\n    return False\n",
        "from src.subject import ne\n\ndef test_ne():\n    assert ne(20, True) == True\n",
        2,
        "    if n != 10 and not on:",
        "    if n != 10 and on:",
    )?;
    assert_eq!(unchanged.class, ExposureClass::Exposed, "{unchanged:?}");
    Ok(())
}

const NE_SOURCE: &str = "def ne(n):\n    if n != 10:\n        return True\n    return False\n";

/// #15287: `n != 11` -> `n != 10` changes the result only for 10 and 11.
/// Input 20 enters the arm both ways, so a strong oracle must not credit
/// `exposed`; an input on either constant does.
#[test]
fn inequality_constant_change_needs_an_input_on_either_constant() -> Result<(), String> {
    for (argument, expected, exposed) in [
        ("20", "True", false),
        ("10", "False", true),
        ("11", "True", true),
    ] {
        let finding = classify_case(
            NE_SOURCE,
            &format!(
                "from src.subject import ne\n\ndef test_ne():\n    assert ne({argument}) == {expected}\n"
            ),
            2,
            "    if n != 11:",
            "    if n != 10:",
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{argument}: {finding:?}"
        );
        if !exposed {
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
            assert_eq!(
                missing_boundary(&finding, "n == 10"),
                Some(
                    "No strong related test call places n equal to 10 or n equal to 11; observed n values: 20"
                )
            );
        }
    }
    Ok(())
}

const MUSL_SOURCE: &str =
    "def is_musl(tag):\n    if tag[:3] != \"mus\":\n        return False\n    return True\n";

fn classify_musl(tests: &str) -> Result<Finding, String> {
    classify_replaced_case(
        MUSL_SOURCE,
        tests,
        2,
        "    if tag[:4] != \"musl\":",
        "    if tag[:3] != \"mus\":",
    )
}

/// #15287: `tag[:4] != "musl"` -> `tag[:3] != "mus"` moves the slice bound
/// and the compared literal together. Both issue inputs give the old and the
/// new comparison the same result, so neither test notices the edit.
#[test]
fn slice_comparison_change_is_weak_when_every_input_gives_both_versions_one_result()
-> Result<(), String> {
    let literal = "from src.subject import is_musl\n\ndef test_musl():\n    assert is_musl(\"musllinux_1_1_x86_64\") is True\n\ndef test_many():\n    assert is_musl(\"manylinux_2_17_x86_64\") is False\n";
    let named = "from src.subject import is_musl\n\nMUSL = \"musllinux_1_1_x86_64\"\nMANY = \"manylinux_2_17_x86_64\"\n\ndef test_musl():\n    assert is_musl(MUSL) is True\n\ndef test_many():\n    assert is_musl(MANY) is False\n";
    for tests in [literal, named] {
        let finding = classify_musl(tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
        assert!(!observed(&finding, "tag[:3] == \"mus\""), "{finding:?}");
    }
    let finding = classify_musl(literal)?;
    assert_eq!(
        missing_boundary(&finding, "(tag[:3] == \"mus\") != (tag[:4] == \"musl\")"),
        Some(
            "No strong related test call gives `tag[:4] != \"musl\"` and `tag[:3] != \"mus\"` different results; observed tag[:3] values: \"man\", \"mus\""
        ),
        "{finding:?}"
    );
    Ok(())
}

/// The control: `"musx"` has the new prefix and not the old one, so the two
/// versions return different values and the exact assertion notices.
#[test]
fn slice_comparison_change_is_exposed_by_an_input_the_two_versions_split() -> Result<(), String> {
    let finding = classify_musl(
        "from src.subject import is_musl\n\ndef test_musx():\n    assert is_musl(\"musx\") is True\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(observed(&finding, "tag[:3] == \"mus\""), "{finding:?}");
    Ok(())
}

/// A sliced operand the owner rebinds, a slice the reader cannot evaluate and
/// an input it cannot read never earn `exposed`.
#[test]
fn slice_comparison_change_fails_closed_on_unread_shapes() -> Result<(), String> {
    let tests = "from src.subject import is_musl\n\ndef test_musx():\n    assert is_musl(\"musx\") is True\n";
    // The owner lowercases the tag first: the call argument is not the value
    // the slice reads.
    let rebound = classify_replaced_case(
        "def is_musl(tag):\n    tag = tag.lower()\n    if tag[:3] != \"mus\":\n        return False\n    return True\n",
        tests,
        3,
        "    if tag[:4] != \"musl\":",
        "    if tag[:3] != \"mus\":",
    )?;
    assert!(!observed(&rebound, "tag[:3] == \"mus\""), "{rebound:?}");
    assert!(rebound.activation.observed_values.is_empty(), "{rebound:?}");
    assert_ne!(rebound.class, ExposureClass::Exposed, "{rebound:?}");
    // A stepped slice and a computed bound are not read.
    for (before, after) in [
        (
            "    if tag[:4:1] != \"musl\":",
            "    if tag[:3:1] != \"mus\":",
        ),
        ("    if tag[:n] != \"musl\":", "    if tag[:m] != \"mus\":"),
        // Only the old comparison is unread: placing the new equality does
        // not show the two versions differ.
        ("    if tag[:n] != \"musl\":", "    if tag[:3] != \"mus\":"),
    ] {
        let source = MUSL_SOURCE.replace("    if tag[:3] != \"mus\":", after);
        let finding = classify_replaced_case(&source, tests, 2, before, after)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{after}: {finding:?}"
        );
    }
    // An escaped input is not sliced.
    let finding = classify_musl(
        "from src.subject import is_musl\n\ndef test_musx():\n    assert is_musl(\"mu\\x73x\") is True\n",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A call that passes nothing takes the parameter's literal default, and the
/// default is judged like any other input: one both versions treat alike
/// earns nothing, one they split does.
#[test]
fn slice_comparison_change_reads_a_default_only_call() -> Result<(), String> {
    for (default, exposed) in [("musllinux", false), ("musx", true)] {
        let source = format!(
            "def is_musl(tag=\"{default}\"):\n    if tag[:3] != \"mus\":\n        return False\n    return True\n"
        );
        let finding = classify_replaced_case(
            &source,
            "from src.subject import is_musl\n\ndef test_default():\n    assert is_musl() is True\n",
            2,
            "    if tag[:4] != \"musl\":",
            "    if tag[:3] != \"mus\":",
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{default}: {finding:?}"
        );
    }
    Ok(())
}

/// Two slices of one name are not independent: every input with `tag[:4] ==
/// "mus"` also has `tag[:3] == "mus"`, so the repair target names the pair of
/// results and not the new equality alone.
#[test]
fn slice_bound_change_names_the_two_results_as_the_repair_target() -> Result<(), String> {
    let after = "    if tag[:4] != \"mus\":";
    let source = MUSL_SOURCE.replace("    if tag[:3] != \"mus\":", after);
    let finding = classify_replaced_case(
        &source,
        "from src.subject import is_musl\n\ndef test_many():\n    assert is_musl(\"many\") is False\n",
        2,
        "    if tag[:3] != \"mus\":",
        after,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "(tag[:4] == \"mus\") != (tag[:3] == \"mus\")").is_some(),
        "{finding:?}"
    );
    assert!(
        missing_boundary(&finding, "tag[:4] == \"mus\"").is_none(),
        "{finding:?}"
    );
    Ok(())
}

/// An escape in a compared literal is not decoded, so it is never the read
/// difference a changed `!=` comparison needs: `"\\u006dusl"` spells `musl`
/// and `"musllinux"` matches both versions.
#[test]
fn slice_comparison_change_does_not_read_an_escaped_literal() -> Result<(), String> {
    let finding = classify_replaced_case(
        MUSL_SOURCE,
        "from src.subject import is_musl\n\ndef test_musl():\n    assert is_musl(\"musllinux\") is True\n",
        2,
        "    if tag[:4] != \"\\u006dusl\":",
        "    if tag[:3] != \"mus\":",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// When the text around the `!=` comparison changes with it, a call can split
/// the whole conditions without splitting the comparisons. `(20, False)`
/// enters neither comparison's equality and still tells `and` from `or`, so
/// the comparison-only witness does not apply.
#[test]
fn inequality_change_with_changed_surroundings_stays_outside_the_gate() -> Result<(), String> {
    let finding = classify_case(
        "def ne(n, on):\n    if n != 10 or on:\n        return True\n    return False\n",
        "from src.subject import ne\n\ndef test_ne():\n    assert ne(20, False) == True\n",
        2,
        "    if n != 11 and on:",
        "    if n != 10 or on:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Python slice bounds: negative and out-of-range bounds clamp.
#[test]
fn slice_comparison_reads_negative_and_clamped_bounds() -> Result<(), String> {
    for (before, after, argument, exposed) in [
        // "ab.py"[-3:] is ".py" and "ab.py"[-2:] is "py": both match.
        ("tag[-3:] != \".py\"", "tag[-2:] != \"py\"", "ab.py", false),
        // "apy"[-3:] is "apy" (no match) and "apy"[-2:] is "py" (match).
        ("tag[-3:] != \".py\"", "tag[-2:] != \"py\"", "apy", true),
        // A bound past the end clamps: "mu"[:4] is "mu", "mu"[:2] is "mu".
        ("tag[:4] != \"mu\"", "tag[:2] != \"mu\"", "mu", false),
        ("tag[:4] != \"mu\"", "tag[:2] != \"mu\"", "mus", true),
    ] {
        let after_line = format!("    if {after}:");
        let source =
            format!("def is_musl(tag):\n{after_line}\n        return False\n    return True\n");
        // Every input here matches the new comparison, so the owner returns
        // `True` after the edit.
        let tests = format!(
            "from src.subject import is_musl\n\ndef test_it():\n    assert is_musl(\"{argument}\") is True\n"
        );
        let finding = classify_replaced_case(
            &source,
            &tests,
            2,
            &format!("    if {before}:"),
            &after_line,
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{after} with {argument}: {finding:?}"
        );
    }
    Ok(())
}

/// Literal `==` still uses the #4559 parametrize expansion: cases that miss
/// both compared constants are weakly exposed; a case on either constant
/// keeps credit.
#[test]
fn equality_predicate_parametrize_off_both_constants_is_weakly_exposed() -> Result<(), String> {
    let finding = classify_case(
        EQ_SOURCE,
        "import pytest\nfrom src.subject import eq\n\n@pytest.mark.parametrize(\"n\", [20, 30])\ndef test_eq(n):\n    assert eq(n) == False\n",
        2,
        "    if n == 11:",
        "    if n == 10:",
    )?;
    assert_owner(&finding, "eq");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(
        missing_boundary(&finding, "n == 10"),
        Some(
            "No strong related test call places n equal to 10 or n equal to 11; observed n values: 20, 30"
        )
    );
    Ok(())
}

#[test]
fn equality_predicate_parametrize_on_either_constant_stays_exposed() -> Result<(), String> {
    for cases in ["[20, 10]", "[11, 30]"] {
        let tests = format!(
            "import pytest\nfrom src.subject import eq\n\n@pytest.mark.parametrize(\"n\", {cases})\ndef test_eq(n):\n    assert eq(n) == False\n"
        );
        let finding = classify_case(EQ_SOURCE, &tests, 2, "    if n == 11:", "    if n == 10:")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{cases}: {finding:?}"
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{cases}"
        );
    }
    Ok(())
}

// #6585: an owner call nested in a wrapper that may ignore its argument is not
// the value the assertion compares, so a strong exact oracle on the wrapper's
// result does not discriminate the changed return.
const PARSE_SOURCE: &str = "def parse(text):\n    return int(text) + 5\n";

#[test]
fn opaque_wrapper_around_owner_call_does_not_credit_exposed() -> Result<(), String> {
    for body in [
        "assert always_true(parse('1')) == True",
        "assert bool(parse('1')) == True",
        "self.assertTrue(always_true(parse('1')))",
        "assert (always_true)(parse('1')) == True",
        "assert always_true(parse('1')) == other.parse('2')",
    ] {
        let finding = classify_case(
            PARSE_SOURCE,
            &format!("from src.subject import parse\n\ndef test_parse():\n    {body}\n"),
            2,
            "    return int(text) + 1",
            "    return int(text) + 5",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn value_preserving_wrapper_around_owner_call_keeps_exposed() -> Result<(), String> {
    for body in [
        "assert parse('1') == 2",
        "assert str(parse('1')) == '2'",
        "assert round(parse('1'), 2) == 2",
        "assert (parse('1')) == 2",
    ] {
        let finding = classify_case(
            PARSE_SOURCE,
            &format!("from src.subject import parse\n\ndef test_parse():\n    {body}\n"),
            2,
            "    return int(text) + 1",
            "    return int(text) + 5",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

// RIPR-SPEC-0238 rule 30: an `==` over a coarse projection of the owner's
// result (nullness, sign, remainder, class name, text length) is shared by the
// old and new value, so it does not discriminate the changed return.
const FEE_SOURCE: &str = "def f(x):\n    return x * 3\n";

#[test]
fn coarse_projection_of_owner_result_does_not_credit_exposed() -> Result<(), String> {
    for body in [
        "self.assertEqual(f(2) is None, False)",
        "self.assertEqual(f(2) > 0, True)",
        "assert f(3) % 3 == 0",
        "self.assertEqual(f(2).__class__.__name__, 'int')",
        "assert len(str(f(3))) == 1",
        "assert all(f(2) > 0 for _ in range(2))",
        "assert [f(2) > 0 for _ in range(2)] == [True, True]",
        "self.assertEqual(f(2) > 0 if True else False, True)",
    ] {
        let finding = classify_case(
            FEE_SOURCE,
            &format!(
                "import unittest\nfrom src.subject import f\n\nclass T(unittest.TestCase):\n    def test_f(self):\n        {body}\n"
            ),
            2,
            "    return x * 2",
            "    return x * 3",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn value_pinning_assertions_beside_a_coarse_projection_keep_exposed() -> Result<(), String> {
    for body in [
        "assert f(3) == 9",
        "self.assertEqual(f(3), 9)",
        "assert f(3) == 9 and f(3) % 3 == 0",
        "assert f(3) + 1 == 10",
    ] {
        let finding = classify_case(
            FEE_SOURCE,
            &format!("from src.subject import f\n\ndef test_f():\n    {body}\n"),
            2,
            "    return x * 2",
            "    return x * 3",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn length_of_a_changed_element_expression_does_not_credit_exposed() -> Result<(), String> {
    let source = "def gen(n):\n    for i in range(n):\n        yield i * 3\n";
    let tests =
        |body: &str| format!("from src.subject import gen\n\ndef test_gen():\n    {body}\n");
    for body in [
        "assert len(list(gen(3))) == 3",
        "assert gen(3).__class__.__name__ == 'generator'",
    ] {
        let finding = classify_case(
            source,
            &tests(body),
            3,
            "        yield i * 2",
            "        yield i * 3",
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}");
    }
    // The elements themselves are still pinned.
    let finding = classify_case(
        source,
        &tests("assert list(gen(3)) == [0, 3, 6]"),
        3,
        "        yield i * 2",
        "        yield i * 3",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// Changed-line classification with both the old line and the new-side source
/// threaded in, matching the production diff path.
fn classify_edit_case(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

// #9426: a reversing flip (`>` -> `<`) differs for every unequal pair, so a
// strong exact call on unequal literals discriminates it; the `a == b`
// boundary is not what changed.
#[test]
fn reversing_flip_with_unequal_inputs_is_not_a_boundary_gap() -> Result<(), String> {
    let finding = classify_edit_case(
        "def biggest(a, b):\n    return a if a < b else b\n",
        "from src.subject import biggest\n\ndef test_biggest():\n    assert biggest(2, 9) == 9\n",
        2,
        "    return a if a > b else b",
        "    return a if a < b else b",
    )?;
    assert_owner(&finding, "biggest");
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(finding.activation.missing_discriminators.is_empty());
    Ok(())
}

// Discriminating negative: an adjacent flip (`>` -> `>=`) keeps the boundary
// requirement even with unequal inputs.
#[test]
fn adjacent_flip_with_unequal_inputs_stays_a_boundary_gap() -> Result<(), String> {
    // The two sides differ at the limit: for `a if a >= b else b` they agree
    // there, and no test is asked for (#21910).
    let finding = classify_edit_case(
        "def biggest(a, b):\n    return a if a >= b else 0\n",
        "from src.subject import biggest\n\ndef test_biggest():\n    assert biggest(2, 9) == 0\n",
        2,
        "    return a if a > b else 0",
        "    return a if a >= b else 0",
    )?;
    assert_owner(&finding, "biggest");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "a == b").is_some(),
        "{finding:?}"
    );
    Ok(())
}

// #9426: `start` is rebound in the loop body, so the argument 3 reaches 0
// inside the owner; the boundary is unknown, not missing.
#[test]
fn rebound_loop_operand_declines_the_boundary_gap() -> Result<(), String> {
    let finding = classify_edit_case(
        "def countdown(start):\n    while start >= 0:\n        yield start\n        start -= 1\n",
        "from src.subject import countdown\n\ndef test_countdown():\n    assert list(countdown(3)) == [3, 2, 1]\n",
        2,
        "    while start > 0:",
        "    while start >= 0:",
    )?;
    assert_owner(&finding, "countdown");
    assert!(
        missing_boundary(&finding, "start == 0").is_none(),
        "{finding:?}"
    );
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// Discriminating negative: a parameter named only in `if ...:` headers (the
// trailing `:` is not an annotation) is not rebound and keeps the gap.
#[test]
fn parameter_in_condition_headers_keeps_the_boundary_gap() -> Result<(), String> {
    let finding = classify_edit_case(
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
        "from src.subject import apply_discount\n\ndef test_apply_discount():\n    assert apply_discount(150, 100) == 140\n",
        2,
        "    if amount > threshold:",
        "    if amount >= threshold:",
    )?;
    assert_owner(&finding, "apply_discount");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// Discriminating negative: a local assigned once from a parameter is not a
// call-bound operand, so its assignment must not decline the boundary gap.
#[test]
fn derived_local_operand_keeps_the_boundary_gap() -> Result<(), String> {
    let finding = classify_edit_case(
        "def parse_age(text):\n    age = int(text)\n    if age <= 0:\n        raise ValueError('bad')\n    return age\n",
        "import pytest\nfrom src.subject import parse_age\n\ndef test_parse_age():\n    assert parse_age('5') == 5\n    with pytest.raises(ValueError):\n        parse_age('-1')\n",
        3,
        "    if age < 0:",
        "    if age <= 0:",
    )?;
    assert_owner(&finding, "parse_age");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// Discriminating negative: the same adjacent flip with the operand never
// rebound keeps the gap.
#[test]
fn unrebound_loop_operand_keeps_the_boundary_gap() -> Result<(), String> {
    let finding = classify_edit_case(
        "def gate(start):\n    while start >= 0:\n        return start\n    return 0\n",
        "from src.subject import gate\n\ndef test_gate():\n    assert gate(3) == 3\n",
        2,
        "    while start > 0:",
        "    while start >= 0:",
    )?;
    assert_owner(&finding, "gate");
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "start == 0").is_some(),
        "{finding:?}"
    );
    Ok(())
}

// #9185: a message-only change to a `raise` is discriminated by a `match=`
// pattern only when the pattern accepts one message and rejects the other.
const CHECK_SOURCE: &str = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    return x\n";
const CHECK_OLD_LINE: &str = "        raise ValueError(\"negative value: must be at least zero\")";
const CHECK_NEW_LINE: &str = "        raise ValueError(\"negative value: must be at most zero\")";

fn classify_message_change(source: &str, tests: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        3,
        CHECK_NEW_LINE,
        Some(CHECK_OLD_LINE),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "message change must produce a finding".to_string())
}

#[test]
fn message_only_change_under_a_pattern_that_fits_both_messages_is_weakly_exposed()
-> Result<(), String> {
    for tests in [
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"negative value\"):\n        check(-1)\n",
        "import unittest\nfrom src.subject import check\n\nclass T(unittest.TestCase):\n    def test_negative(self):\n        with self.assertRaisesRegex(ValueError, \"negative value\"):\n            check(-1)\n",
        // `.` is the regex wildcard and still matches both messages.
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"negative.value: must be at\"):\n        check(-1)\n",
    ] {
        let finding = classify_message_change(CHECK_SOURCE, tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(
            reason.contains("matches the old message \"negative value: must be at least zero\""),
            "{reason}"
        );
    }
    Ok(())
}

#[test]
fn message_only_change_stays_exposed_when_a_pattern_rejects_the_old_message() -> Result<(), String>
{
    // One pattern that tells the messages apart is enough to discriminate.
    for tests in [
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"at most zero\"):\n        check(-1)\n",
        "import pytest\nfrom src.subject import check\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"negative value\"):\n        check(-1)\n\ndef test_b():\n    with pytest.raises(ValueError, match=\"at most\"):\n        check(-2)\n",
    ] {
        let finding = classify_message_change(CHECK_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn message_only_change_fails_open_on_unreadable_patterns_and_assertions() -> Result<(), String> {
    for tests in [
        // Syntax the pattern reader does not evaluate.
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=r'\\bnegative'):\n        check(-1)\n",
        // A non-literal pattern.
        "import pytest\nfrom src.subject import check\n\nPATTERN = build()\n\ndef test_negative():\n    with pytest.raises(ValueError, match=PATTERN):\n        check(-1)\n",
        // A comparison of the whole message is read by other rules.
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError) as exc:\n        check(-1)\n    assert str(exc.value) == \"negative value: must be at most zero\"\n",
    ] {
        let finding = classify_message_change(CHECK_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn message_only_change_stays_exposed_when_a_bound_comparison_rejects_the_old_message()
-> Result<(), String> {
    // The pattern fits both messages, but the joined `str(exc.value) == ...`
    // comparison (rule 14) pins the new text: the gate must fail open.
    let finding = classify_message_change(
        CHECK_SOURCE,
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"negative value\") as exc:\n        check(-1)\n    assert str(exc.value) == \"negative value: must be at most zero\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const LOAD_SOURCE: &str = "def load(fp):\n    try:\n        fp.read()\n    except AttributeError:\n        raise TypeError(\"File must be opened in binary mode\") from None\n    return \"\"\n";
const LOAD_OLD: &str = "        raise TypeError(\"File must be opened in binary mode\") from None";
const LOAD_NEW: &str =
    "        raise TypeError(\"File should be opened in binary mode\") from None";

fn classify_load_message_change(tests: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, LOAD_SOURCE);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    let source = LOAD_SOURCE.replace(LOAD_OLD, LOAD_NEW);
    classify_change_with_source(
        file,
        5,
        LOAD_NEW,
        Some(LOAD_OLD),
        &owners,
        &tests,
        Some(&source),
    )
    .ok_or_else(|| "expected a finding".to_string())
}

#[test]
fn assertin_literal_membership_pins_changed_exception_message() -> Result<(), String> {
    let tests = "import unittest\nfrom io import StringIO\nfrom src.subject import load\n\nclass LoadTests(unittest.TestCase):\n    def test_incorrect_load(self):\n        with self.assertRaises(TypeError) as exc_info:\n            load(StringIO(\"x=1\"))\n        self.assertIn(\n            str(exc_info.exception),\n            (\"File must be opened in binary mode\", \"bytes object expected; got str\"),\n        )\n";
    let finding = classify_load_message_change(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Strong,
        "{finding:?}"
    );
    assert_eq!(
        finding.related_tests[0].oracle_kind,
        OracleKind::ExactErrorVariant,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn assertin_conjunct_and_chain_pins_changed_exception_message() -> Result<(), String> {
    let tests = "import pytest\nfrom io import StringIO\nfrom src.subject import load\n\ndef test_incorrect_load():\n    with pytest.raises(TypeError) as exc_info:\n        load(StringIO(\"x=1\"))\n    assert len(exc_info.value.args) == 1 and str(exc_info.value) in (\n        \"File must be opened in binary mode\",\n        \"bytes object expected; got str\",\n    )\n";
    let finding = classify_load_message_change(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn assertin_literal_set_conjunct_pins_changed_exception_message() -> Result<(), String> {
    let tests = "import pytest\nfrom io import StringIO\nfrom src.subject import load\n\ndef test_incorrect_load():\n    with pytest.raises(TypeError) as exc_info:\n        load(StringIO(\"x=1\"))\n    assert len(exc_info.value.args) == 1 and str(exc_info.value) in {\n        \"File must be opened in binary mode\",\n        \"bytes object expected; got str\",\n    }\n";
    let finding = classify_load_message_change(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn assertin_literal_membership_fails_closed_when_both_messages_match() -> Result<(), String> {
    let tests = "import unittest\nfrom io import StringIO\nfrom src.subject import load\n\nclass LoadTests(unittest.TestCase):\n    def test_incorrect_load(self):\n        with self.assertRaises(TypeError) as exc_info:\n            load(StringIO(\"x=1\"))\n        self.assertIn(\n            str(exc_info.exception),\n            (\"File must be opened in binary mode\", \"File should be opened in binary mode\"),\n        )\n";
    let finding = classify_load_message_change(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn assertin_membership_fails_closed_for_dynamic_container() -> Result<(), String> {
    let tests = "import unittest\nfrom io import StringIO\nfrom src.subject import load\n\nMSG = \"File must be opened in binary mode\"\n\nclass LoadTests(unittest.TestCase):\n    def test_incorrect_load(self):\n        with self.assertRaises(TypeError) as exc_info:\n            load(StringIO(\"x=1\"))\n        self.assertIn(str(exc_info.exception), (MSG, \"bytes object expected; got str\"))\n";
    let finding = classify_load_message_change(tests)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn assertin_membership_fails_closed_for_unrelated_exception_read() -> Result<(), String> {
    let tests = "import unittest\nfrom io import StringIO\nfrom src.subject import load\n\nclass LoadTests(unittest.TestCase):\n    def test_incorrect_load(self):\n        with self.assertRaises(TypeError) as exc_info:\n            load(StringIO(\"x=1\"))\n        other = ValueError(\"x\")\n        self.assertIn(str(other), (\"File must be opened in binary mode\", \"bytes object expected; got str\"))\n";
    let finding = classify_load_message_change(tests)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #16972: a literal pattern that matches neither the old nor the new message
// of the changed raise pins a sibling raise of the same owner, so it does not
// credit the message edit.
const SIBLING_SOURCE: &str = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        raise ValueError(\"too large\")\n    return x\n";

// Inputs are opaque (`int("10")`): a readable literal outside the `x < 0` arm
// lets the guard-arm discriminator decide the finding and hide the rule here.
fn sibling_tests(exception: &str, patterns: &[(&str, i32)]) -> String {
    let mut tests = String::from(
        "import unittest\nfrom src.subject import check\n\nclass T(unittest.TestCase):\n    def test_value(self):\n        self.assertEqual(check(1), 1)\n\n    def test_negative(self):\n        self.assertRaises(ValueError, lambda: check(-1))\n",
    );
    for (index, (pattern, input)) in patterns.iter().enumerate() {
        tests.push_str(&format!(
            "\n    def test_message_{index}(self):\n        self.assertRaisesRegex({exception}, \"{pattern}\", lambda: check(int(\"{input}\")))\n"
        ));
    }
    tests
}

#[test]
fn message_only_change_under_a_sibling_raise_pattern_is_weakly_exposed() -> Result<(), String> {
    for patterns in [
        vec![("too large", 10)],
        // A sibling pattern beside one that fits both messages.
        vec![("too large", 10), ("negative value", -1)],
    ] {
        let tests = sibling_tests("ValueError", &patterns);
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains("`too large`"), "{reason}");
        assert!(
            reason.contains("match neither") || reason.contains("matches neither"),
            "{reason}"
        );
    }
    Ok(())
}

#[test]
fn base_exception_sibling_message_pin_reads_only_the_matching_raise() -> Result<(), String> {
    let file = Path::new("src/subject.py");
    let source = SIBLING_SOURCE.replace("ValueError", "BaseException");
    let owners = extract_owners(file, &source);
    for (pattern, input, expected) in [
        ("too large", 10, ExposureClass::WeaklyExposed),
        ("at least zero", -1, ExposureClass::Exposed),
    ] {
        let text = sibling_tests("BaseException", &[(pattern, input)]);
        let tests = extract_tests(Path::new("tests/test_subject.py"), &text);
        let finding = classify_change_with_source(
            file,
            3,
            &CHECK_NEW_LINE.replace("ValueError", "BaseException"),
            Some(&CHECK_OLD_LINE.replace("ValueError", "BaseException")),
            &owners,
            &tests,
            Some(&source),
        )
        .ok_or_else(|| format!("no finding for {pattern}"))?;
        assert_eq!(finding.class, expected, "{pattern}: {finding:?}");
    }
    Ok(())
}

#[test]
fn message_only_change_stays_exposed_when_a_pattern_pins_the_changed_raise() -> Result<(), String> {
    // A sibling pattern does not hide one that matches exactly one message of
    // the changed raise: the old text only (the test still expects it) or the
    // new text only (the test was updated with the edit).
    for patterns in [
        vec![("too large", 10), ("at least zero", -1)],
        vec![("too large", 10), ("at most zero", -1)],
        vec![("at least zero", -1)],
        // A pattern with regex syntax can tell the messages apart as well;
        // the gate does not read regexes, so it leaves the credit alone.
        vec![("too large", 10), ("negative.*at least", -1)],
    ] {
        let tests = sibling_tests("ValueError", &patterns);
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

// #17016: when the unchanged sibling raise carries the same OLD message, a
// stale pattern can pass on that sibling without executing the edited raise.
const SAME_MESSAGE_SIBLING_SOURCE: &str = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        raise ValueError(\"negative value: must be at least zero\")\n    return x\n";

#[test]
fn same_message_sibling_pattern_without_raise_reach_is_weakly_exposed() -> Result<(), String> {
    for tests in [
        // The input intentionally cannot be read: static evidence knows the
        // assertion may hit either raise, so the stale pattern must not credit
        // the edited one.
        "import unittest\nfrom src.subject import check\n\nclass T(unittest.TestCase):\n    def test_large(self):\n        self.assertRaisesRegex(ValueError, \"at least zero\", lambda: check(int(\"10\")))\n",
        "import pytest\nfrom src.subject import check\n\ndef test_large():\n    with pytest.raises(ValueError, match=\"at least zero\"):\n        check(int(\"10\"))\n",
        // A local alias row is not resolved by the call-row reader. Withhold
        // credit rather than letting a later direct call that the first raise
        // may prevent from running prove reach.
        "import pytest\nfrom src.subject import check\n\ndef test_large():\n    with pytest.raises(ValueError, match=\"at least zero\"):\n        runner = check\n        runner(int(\"10\"))\n        check(-1)\n",
    ] {
        let finding = classify_message_change(SAME_MESSAGE_SIBLING_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains("unchanged sibling raise"), "{reason}");
        assert!(reason.contains("`at least zero`"), "{reason}");
    }
    Ok(())
}

#[test]
fn chained_same_message_sibling_without_raise_reach_is_weakly_exposed() -> Result<(), String> {
    // #17016 review: `from None` only changes the traceback; the unchanged
    // sibling still raises `ValueError` with the old message.
    let source = SAME_MESSAGE_SIBLING_SOURCE.replace(
        "raise ValueError(\"negative value: must be at least zero\")",
        "raise ValueError(\"negative value: must be at least zero\") from None",
    );
    if !source.contains("from None") {
        return Err("fixture rewrite did not apply".to_string());
    }
    let finding = classify_message_change(
        &source,
        "import pytest\nfrom src.subject import check\n\ndef test_large():\n    with pytest.raises(ValueError, match=\"at least zero\"):\n        check(int(\"10\"))\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
        .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
    assert!(reason.contains("unchanged sibling raise"), "{reason}");
    Ok(())
}

#[test]
fn same_message_sibling_pattern_reaching_the_changed_raise_stays_exposed() -> Result<(), String> {
    // `check(-1)` provably enters the edited `x < 0` arm, so the stale pattern
    // really does discriminate the message edit even though the sibling exists.
    let finding = classify_message_change(
        SAME_MESSAGE_SIBLING_SOURCE,
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"at least zero\"):\n        check(-1)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn sibling_raise_pattern_fails_open_when_str_may_not_be_the_message() -> Result<(), String> {
    // A custom class that defines `__str__` (an empty one keeps the message,
    // #17973), `KeyError` quotes its argument, and
    // a module-level rebinding of the builtin can be either: a pattern that
    // misses the raw messages is not read as pinning another raise.
    let custom = SIBLING_SOURCE
        .replace("ValueError(\"negative", "BadInput(\"negative")
        .replace(
            "def check",
            "class BadInput(Exception):\n    def __str__(self):\n        return \"bad input\"\n\n\ndef check",
        );
    let custom_old = CHECK_OLD_LINE.replace("ValueError", "BadInput");
    let custom_new = CHECK_NEW_LINE.replace("ValueError", "BadInput");
    let key = SIBLING_SOURCE.replace("ValueError(\"negative", "KeyError(\"negative");
    let key_old = CHECK_OLD_LINE.replace("ValueError", "KeyError");
    let key_new = CHECK_NEW_LINE.replace("ValueError", "KeyError");
    let rebound =
        format!("ValueError = type(\"ValueError\", (Exception,), {{}})\n\n\n{SIBLING_SOURCE}");
    for (source, line, new_line, old_line, exception) in [
        (
            custom.as_str(),
            8,
            custom_new.as_str(),
            custom_old.as_str(),
            "BadInput",
        ),
        (
            key.as_str(),
            3,
            key_new.as_str(),
            key_old.as_str(),
            "KeyError",
        ),
        (
            rebound.as_str(),
            6,
            CHECK_NEW_LINE,
            CHECK_OLD_LINE,
            "ValueError",
        ),
    ] {
        let file = Path::new("src/subject.py");
        let owners = extract_owners(file, source);
        let tests_text = sibling_tests(exception, &[("too large", 10)]);
        let tests = extract_tests(Path::new("tests/test_subject.py"), &tests_text);
        let finding = classify_change_with_source(
            file,
            line,
            new_line,
            Some(old_line),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| format!("{exception}: message change must produce a finding"))?;
        assert!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_none(),
            "{exception}: {finding:?}"
        );
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{exception}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn sibling_raise_pattern_reads_the_with_and_match_forms() -> Result<(), String> {
    // The context-manager `assertRaisesRegex` and `pytest.raises(match=...)`
    // forms read like the callable form: a pattern on the sibling raise does
    // not credit the changed raise's message.
    for tests in [
        "import unittest\nfrom src.subject import check\n\nclass T(unittest.TestCase):\n    def test_value(self):\n        self.assertEqual(check(1), 1)\n\n    def test_large(self):\n        with self.assertRaisesRegex(ValueError, \"too large\"):\n            check(int(\"10\"))\n",
        "import pytest\nfrom src.subject import check\n\ndef test_value():\n    assert check(1) == 1\n\ndef test_large():\n    with pytest.raises(ValueError, match=\"too large\"):\n        check(int(\"10\"))\n",
    ] {
        let finding = classify_message_change(SIBLING_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains("matches neither"), "{reason}");
    }
    Ok(())
}

#[test]
fn matches_neither_pattern_reads_without_a_sibling_raise_or_with_an_unrelated_try()
-> Result<(), String> {
    // #17580: the related test passes before the edit, so a pattern that can
    // match neither message pins a raise elsewhere, whether a sibling of the
    // owner or one in a callee (wcwidth `clip`, whose other `match=` patterns
    // pin its painter's raises). A `try` / `with` of the owner that does not
    // enclose the changed raise cannot catch it (python-semver
    // `Version.parse`).
    let lone = "def paint(x):\n    if x > 9:\n        raise ValueError(\"too large\")\n    return x\n\n\ndef check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    return paint(x)\n";
    let try_elsewhere = "def check(x):\n    try:\n        x = int(x)\n    except ValueError:\n        pass\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    with open(\"/dev/null\"):\n        pass\n    return x\n";
    for (shape, source, line) in [("lone raise", lone, 9), ("try elsewhere", try_elsewhere, 7)] {
        let file = Path::new("src/subject.py");
        let owners = extract_owners(file, source);
        let tests_text = sibling_tests("ValueError", &[("too large", 10)]);
        let tests = extract_tests(Path::new("tests/test_subject.py"), &tests_text);
        let finding = classify_change_with_source(
            file,
            line,
            CHECK_NEW_LINE,
            Some(CHECK_OLD_LINE),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| format!("{shape}: message change must produce a finding"))?;
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("{shape}: missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains("matches neither"), "{shape}: {reason}");
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{shape}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn test_side_translation_keeps_exposed_credit() -> Result<(), String> {
    // #17580 review: a test that catches the raise inside its own assertion
    // and re-raises it as another class or with other text observes this
    // message after all (real pytest goes red when it changes), so neither
    // the other-class nor the matches-neither reading may remove the credit.
    let head = "import pytest\nimport unittest\nfrom contextlib import contextmanager\nfrom src.subject import check\n";
    let index = "\ndef test_index():\n    with pytest.raises(IndexError, match=\"must be at most zero\"):\n        try:\n            check(int(\"-1\"))\n        except ValueError as err:\n            raise IndexError(str(err))\n";
    let unittest_index = "\nclass T(unittest.TestCase):\n    def test_index(self):\n        with self.assertRaisesRegex(IndexError, \"must be at most zero\"):\n            try:\n                check(int(\"-1\"))\n            except ValueError as err:\n                raise IndexError(str(err))\n";
    let prefixed = "\ndef test_prefixed():\n    with pytest.raises(ValueError, match=\"bad: negative value: must be at most\"):\n        try:\n            check(int(\"-1\"))\n        except ValueError as err:\n            raise ValueError(\"bad: \" + str(err))\n";
    let wrapper = "\n@contextmanager\ndef as_index():\n    try:\n        yield\n    except ValueError as err:\n        raise IndexError(str(err))\n\ndef test_wrapped():\n    with pytest.raises(IndexError, match=\"must be at most zero\"):\n        with as_index():\n            check(int(\"-1\"))\n";
    let combined = "\n@contextmanager\ndef as_index():\n    try:\n        yield\n    except ValueError as err:\n        raise IndexError(str(err))\n\ndef test_wrapped():\n    with pytest.raises(IndexError, match=\"must be at most zero\"), as_index():\n        check(int(\"-1\"))\n";
    let helper = "\ndef run(x):\n    try:\n        return check(x)\n    except ValueError as err:\n        raise IndexError(str(err))\n\ndef test_helper():\n    with pytest.raises(IndexError, match=\"must be at most zero\"):\n        run(int(\"-1\"))\n        check(int(\"-1\"))\n";
    let method = "\nclass T(unittest.TestCase):\n    def run_check(self, x):\n        try:\n            return check(x)\n        except ValueError as err:\n            raise IndexError(str(err))\n\n    def test_index(self):\n        with self.assertRaisesRegex(IndexError, \"must be at most zero\"):\n            self.run_check(int(\"-1\"))\n            check(int(\"-1\"))\n";
    let parenthesized = combined.replace(
        "with pytest.raises(IndexError, match=\"must be at most zero\"), as_index():",
        "with (pytest.raises(IndexError, match=\"must be at most zero\"), as_index()):",
    );
    let spaced_helper = helper.replace("        run(int", "        run (int");
    let spaced_method = method.replace("self.run_check(int", "self . run_check (int");
    assert_ne!(parenthesized, combined, "parenthesized variant must differ");
    assert_ne!(spaced_helper, helper, "spaced helper variant must differ");
    assert_ne!(spaced_method, method, "spaced method variant must differ");
    for (shape, body) in [
        ("pytest other class", index),
        ("unittest other class", unittest_index),
        ("prefixed message", prefixed),
        ("nested with", wrapper),
        ("multi-item with", combined),
        ("same-file helper", helper),
        ("self method", method),
        ("parenthesized with", parenthesized.as_str()),
        ("spaced helper call", spaced_helper.as_str()),
        ("spaced self method", spaced_method.as_str()),
    ] {
        let tests = format!("{head}{body}");
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        assert!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_none(),
            "{shape}: {finding:?}"
        );
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{shape}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn sibling_raise_pattern_fails_open_when_the_changed_raise_may_be_wrapped() -> Result<(), String> {
    // A `try` / `with` around the changed raise could re-raise its message
    // wrapped in text the pattern does match, and a raise in a nested `def`
    // may run under such a block, so a matches-neither pattern is not read.
    let nested = "def check(x):\n    def fail():\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        raise ValueError(\"too large\")\n    try:\n        if x < 0:\n            fail()\n    except ValueError as error:\n        raise ValueError(f\"check: {error}\")\n    return x\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, nested);
    let tests_text = sibling_tests(
        "ValueError",
        &[("check. negative value. must be at least", -1)],
    );
    let tests = extract_tests(Path::new("tests/test_subject.py"), &tests_text);
    let finding = classify_change_with_source(
        file,
        3,
        CHECK_NEW_LINE,
        Some(CHECK_OLD_LINE),
        &owners,
        &tests,
        Some(nested),
    )
    .ok_or_else(|| "nested raise: message change must produce a finding".to_string())?;
    assert!(
        missing_boundary(&finding, "message \"negative value: must be at most zero\"").is_none(),
        "nested raise: {finding:?}"
    );

    let try_wrapped = "def check(x):\n    try:\n        if x < 0:\n            raise ValueError(\"negative value: must be at most zero\")\n        if x > 9:\n            raise ValueError(\"too large\")\n    except ValueError as error:\n        raise ValueError(f\"check: {error}\")\n    return x\n";
    let with_wrapped = "def check(x):\n    with prefixed_errors(\"check\"):\n        if x < 0:\n            raise ValueError(\"negative value: must be at most zero\")\n        if x > 9:\n            raise ValueError(\"too large\")\n    return x\n";
    for (shape, source) in [("try", try_wrapped), ("with", with_wrapped)] {
        let file = Path::new("src/subject.py");
        let owners = extract_owners(file, source);
        let tests_text = sibling_tests(
            "ValueError",
            &[("check. negative value. must be at least", -1)],
        );
        let tests = extract_tests(Path::new("tests/test_subject.py"), &tests_text);
        let finding = classify_change_with_source(
            file,
            4,
            &format!("    {CHECK_NEW_LINE}"),
            Some(&format!("    {CHECK_OLD_LINE}")),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| format!("{shape}-wrapped raise: message change must produce a finding"))?;
        assert!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_none(),
            "{shape}-wrapped raise: {finding:?}"
        );
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{shape}-wrapped raise: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn sibling_raise_message_pin_preserves_explicit_and_joined_class_writes() -> Result<(), String> {
    let imports = "import unittest\nfrom src import subject\nfrom src.subject import check\n\nclass TaggedError(ValueError):\n    def __str__(self):\n        return 'tag: ' + super().__str__()\n\n";
    let class = "class T(unittest.TestCase):\n";
    let setup = "    def setUp(self):\n        subject.ValueError = TaggedError\n";
    let test = "    def test_message(self):\n";
    for (setup, writer, pattern, input, expected) in [
        (
            setup,
            "",
            "tag: negative value: must be at least",
            "-1",
            ExposureClass::Exposed,
        ),
        (
            "",
            "setattr(subject, 'Value' 'Error', TaggedError)",
            "tag: negative value: must be at least",
            "-1",
            ExposureClass::Exposed,
        ),
        (
            "",
            "vars(subject)['Value' 'Error'] = TaggedError",
            "tag: negative value: must be at least",
            "-1",
            ExposureClass::Exposed,
        ),
        (
            "",
            r"setattr(subject, 'Va\x6cue' 'Error', TaggedError)",
            "tag: negative value: must be at least",
            "-1",
            ExposureClass::Exposed,
        ),
        (
            "",
            "setattr(subject, 'ValueError' 'Other', TaggedError)",
            "too large",
            "10",
            ExposureClass::WeaklyExposed,
        ),
        ("", "", "too large", "10", ExposureClass::WeaklyExposed),
    ] {
        // The dynamic namespace read adds a wildcard for the file. Only a
        // write naming this exception changes the message-pin decision.
        let text = format!(
            "{imports}namespace = globals()\n\n{class}{setup}{test}        {writer}\n        self.assertRaisesRegex(ValueError, '{pattern}', lambda: check(int('{input}')))\n"
        );
        let finding = classify_message_change(SIBLING_SOURCE, &text)?;
        assert_eq!(finding.class, expected, "{text}: {finding:?}");
    }
    Ok(())
}

#[test]
fn sibling_raise_pattern_fails_open_when_a_related_test_may_rebind_the_class() -> Result<(), String>
{
    // A related test that rebinds the raised class where the owner looks it
    // up (`subject.ValueError = TaggedError` with a custom `__str__`) can make
    // a pattern that matches neither raw message tell the edit apart. The
    // control without the rebinding stays weak, so the rebinding is what keeps
    // the credit.
    let imports = "import unittest\nfrom unittest.mock import patch\nimport src.subject as subject\nfrom src.subject import check\n\nclass TaggedError(ValueError):\n    def __str__(self):\n        return \"tag: \" + super().__str__()\n\n";
    let class_head = "class T(unittest.TestCase):\n    def test_negative(self):\n        self.assertRaises(ValueError, lambda: check(-1))\n\n";
    let setup = "    def setUp(self):\n        subject.ValueError = TaggedError\n\n";
    let test_head = "    def test_tagged(self):\n";
    let patched_head =
        "    @patch(\"src.subject.ValueError\", TaggedError)\n    def test_tagged(self):\n";
    let assertion = "        self.assertRaisesRegex(ValueError, \"tag: negative value: must be at most\", lambda: check(-1))\n";
    let module_level = "subject.ValueError = TaggedError\n\n";
    let in_body = "        subject.ValueError = TaggedError\n";
    let by_setattr = "        setattr(subject, \"ValueError\", TaggedError)\n";
    let by_keyword =
        "        with patch.multiple(subject, ValueError=TaggedError):\n            pass\n";
    // Reads are not writes: a regex literal that spells the class name and a
    // plain alias of the builtin keep the sibling-pattern correction.
    let regex_literal = "\n    def test_named(self):\n        self.assertRaisesRegex(ValueError, \"ValueError\", lambda: check(10))\n";
    let alias_read = "        alias = builtins.ValueError\n";
    // `unpatched` contains `patch` only as a substring, not as a writer.
    let writer_substring = "\n    def test_named(self):\n        self.assertRaisesRegex(ValueError, \"ValueError\", lambda: check(10), msg=\"unpatched\")\n";
    // A writer's name inside a diagnostic string is not a writer call.
    let writer_in_message = "\n    def test_named(self):\n        with self.assertRaisesRegex(ValueError, \"ValueError\", msg=\"failed to apply patch\"):\n            check(10)\n";
    let writer_as_message = "\n    def test_named(self):\n        with self.assertRaisesRegex(ValueError, \"ValueError\", msg=\"patch\"):\n            check(10)\n";
    let by_patch_object =
        "        with patch.object(subject, \"ValueError\", TaggedError):\n            pass\n";
    for (shape, tests, class) in [
        (
            "no rebinding",
            format!("{imports}{class_head}{test_head}{assertion}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "regex literal",
            format!("{imports}{class_head}{test_head}{assertion}{regex_literal}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "writer substring",
            format!("{imports}{class_head}{test_head}{assertion}{writer_substring}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "writer word in a message",
            format!("{imports}{class_head}{test_head}{assertion}{writer_in_message}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "writer name as the whole message",
            format!("{imports}{class_head}{test_head}{assertion}{writer_as_message}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "patch.object",
            format!("{imports}{class_head}{test_head}{by_patch_object}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "alias read",
            format!("{imports}{class_head}{test_head}{alias_read}{assertion}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "module level",
            format!("{imports}{module_level}{class_head}{test_head}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "setUp",
            format!("{imports}{class_head}{setup}{test_head}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "test body",
            format!("{imports}{class_head}{test_head}{in_body}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "setattr",
            format!("{imports}{class_head}{test_head}{by_setattr}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "patch decorator",
            format!("{imports}{class_head}{patched_head}{assertion}"),
            ExposureClass::Exposed,
        ),
        (
            "keyword",
            format!("{imports}{class_head}{test_head}{by_keyword}{assertion}"),
            ExposureClass::Exposed,
        ),
    ] {
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        let message_gap =
            missing_boundary(&finding, "message \"negative value: must be at most zero\"");
        if class == ExposureClass::WeaklyExposed {
            assert_eq!(finding.class, class, "{shape}: {tests}: {finding:?}");
            assert!(message_gap.is_some(), "{shape}: {finding:?}");
        } else {
            // The rebinding keeps the message credit. A module-level
            // statement may also make another rule decline to classify, so
            // only the message gap's absence is pinned there.
            assert!(message_gap.is_none(), "{shape}: {tests}: {finding:?}");
            assert_ne!(
                finding.class,
                ExposureClass::WeaklyExposed,
                "{shape}: {tests}: {finding:?}"
            );
        }
    }
    Ok(())
}

// #9185 two-step form: `msg = "..."` then `raise Exc(msg)` (the attrs
// `default_if_none` shape). The changed line is a plain assignment.
const LOCAL_OLD_LINE: &str = "        msg = \"negative value: must be at least zero\"";
const LOCAL_NEW_LINE: &str = "        msg = \"negative value: must be at most zero\"";
const LOCAL_SOURCE: &str = "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        raise ValueError(msg)\n    return x\n";
const MATCH_NEGATIVE_TEST: &str = "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"negative value\"):\n        check(-1)\n";

fn classify_local_message_change(source: &str, tests: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        3,
        LOCAL_NEW_LINE,
        Some(LOCAL_OLD_LINE),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "message change must produce a finding".to_string())
}

#[test]
fn local_message_change_under_a_pattern_that_fits_both_messages_is_weakly_exposed()
-> Result<(), String> {
    for tests in [
        MATCH_NEGATIVE_TEST,
        "import unittest\nfrom src.subject import check\n\nclass T(unittest.TestCase):\n    def test_negative(self):\n        with self.assertRaisesRegex(ValueError, \"negative value\"):\n            check(-1)\n",
    ] {
        let finding = classify_local_message_change(LOCAL_SOURCE, tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("missing discriminator absent: {finding:?}"))?;
        assert!(
            reason.contains("matches the old message \"negative value: must be at least zero\""),
            "{reason}"
        );
    }
    Ok(())
}

#[test]
fn local_message_change_is_an_error_path_gap_open_and_closed() -> Result<(), String> {
    // #20586: the repair card's wording and the gap id key on the family. A
    // message only a raise reads is an exception, so the card asks for one and
    // the gap keeps its id once a test closes it. The #9185 verdict and credit
    // do not move.
    let finding = classify_local_message_change(LOCAL_SOURCE, MATCH_NEGATIVE_TEST)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        missing_boundary(&finding, "message \"negative value: must be at most zero\"").is_some(),
        "{finding:?}"
    );
    assert_eq!(finding.probe.family, crate::domain::ProbeFamily::ErrorPath);
    let gap = finding
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "canonical gap".to_string())?;
    assert_eq!(gap.behavior_kind, "exception_path");
    let closed = classify_local_message_change(
        LOCAL_SOURCE,
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"at most zero\"):\n        check(-1)\n",
    )?;
    assert_eq!(closed.class, ExposureClass::Exposed, "{closed:?}");
    assert_eq!(
        closed.canonical_gap.as_ref().map(|closed| &closed.id),
        Some(&gap.id),
        "one name, open or closed"
    );
    Ok(())
}

#[test]
fn local_message_change_stays_exposed_when_a_pattern_rejects_the_old_message() -> Result<(), String>
{
    for tests in [
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=\"at most zero\"):\n        check(-1)\n",
        "import pytest\nfrom src.subject import check\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"negative value\"):\n        check(-1)\n\ndef test_b():\n    with pytest.raises(ValueError, match=\"at most\"):\n        check(-2)\n",
    ] {
        let finding = classify_local_message_change(LOCAL_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn local_message_change_fails_open_on_unreadable_patterns() -> Result<(), String> {
    for tests in [
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError, match=r'\\bnegative'):\n        check(-1)\n",
        "import pytest\nfrom src.subject import check\n\nPATTERN = build()\n\ndef test_negative():\n    with pytest.raises(ValueError, match=PATTERN):\n        check(-1)\n",
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(ValueError) as exc:\n        check(-1)\n    assert str(exc.value) == \"negative value: must be at most zero\"\n",
    ] {
        let finding = classify_local_message_change(LOCAL_SOURCE, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn local_message_change_stays_unresolved_unless_the_raise_is_the_only_use() -> Result<(), String> {
    // Each owner mentions `msg` somewhere besides the assignment and one
    // `raise Exc(msg)`, or reaches it dynamically, so the message the pattern
    // reads is not provably the edited literal: the existing verdict stands.
    for source in [
        // A second use of the message.
        "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        log(msg)\n        raise ValueError(msg)\n    return x\n",
        // A rebind before the raise.
        "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        msg = msg2(x)\n        raise ValueError(msg)\n    return x\n",
        // The raise transforms the message.
        "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        raise ValueError(msg.upper())\n    return x\n",
        // The name is a parameter the caller can bind.
        "def check(x, msg=None):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        raise ValueError(msg)\n    return x\n",
        // Dynamic scope access can rebind the name.
        "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        locals().update(msg=other())\n        raise ValueError(msg)\n    return x\n",
        // No raise reads the message.
        "def check(x):\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        return msg\n    raise ValueError(\"negative value\")\n",
        // The raise comes before the assignment.
        "def check(x):\n    if x < 0:\n        raise ValueError(msg)\n        msg = \"negative value: must be at most zero\"\n    return x\n",
    ] {
        let finding = classify_local_message_change(source, MATCH_NEGATIVE_TEST)?;
        assert_ne!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}: {finding:?}"
        );
        assert!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_none(),
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn exception_class_change_is_not_a_message_only_change() -> Result<(), String> {
    let file = Path::new("src/subject.py");
    let source = "def check(x):\n    if x < 0:\n        raise TypeError(\"negative value: must be at most zero\")\n    return x\n";
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom src.subject import check\n\ndef test_negative():\n    with pytest.raises(TypeError, match=\"negative value\"):\n        check(-1)\n",
    );
    let finding = classify_change_with_source(
        file,
        3,
        "        raise TypeError(\"negative value: must be at most zero\")",
        Some(CHECK_OLD_LINE),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "class change must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #9919: the guarded-arm gate EXCLUDES a call, so it may only decide from
// literals it reads exactly. A non-decimal numeric literal or an escaped
// string literal is not read through its parsed value, so the comparison is
// unreadable and the verdict stays what the oracle alone gives.
#[test]
fn unreadable_guard_literals_fail_open_to_the_oracle_verdict() -> Result<(), String> {
    for (source, call) in [
        // `"A" == "\x41"` holds in Python, so quote("A") enters the arm.
        (
            "def quote(name):\n    if name == \"\\x41\":\n        return 42\n    return 0\n",
            "quote(\"A\")",
        ),
        (
            "def quote(name):\n    if name == \"A\":\n        return 42\n    return 0\n",
            "quote(\"\\x41\")",
        ),
        // `16 == 0x10` holds in Python, so quote(16) enters the arm.
        (
            "def quote(x):\n    if x == 0x10:\n        return 42\n    return 0\n",
            "quote(16)",
        ),
        (
            "def quote(x):\n    if x == 16:\n        return 42\n    return 0\n",
            "quote(0x10)",
        ),
    ] {
        let tests = format!(
            "from src.subject import quote\n\ndef test_quote():\n    assert {call} == 42\n"
        );
        let finding = classify_added_case(source, &tests, 3, "        return 42")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source} {call}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn plain_decimal_and_plain_string_guard_literals_still_evaluate() -> Result<(), String> {
    for (source, call) in [
        (
            "def quote(name):\n    if name == \"A\":\n        return 42\n    return 0\n",
            "quote(\"B\")",
        ),
        (
            "def quote(x):\n    if x == 16:\n        return 42\n    return 0\n",
            "quote(5)",
        ),
    ] {
        let tests = format!(
            "from src.subject import quote\n\ndef test_quote():\n    assert {call} == 42\n"
        );
        let finding = classify_added_case(source, &tests, 3, "        return 42")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source} {call}: {finding:?}"
        );
    }
    Ok(())
}

// `!=` guards are read through the same equality owner. An early exit on
// `name != "\x41"` is NOT taken by "A" in Python (they are equal), so the
// fallthrough return runs; reading the raw text would call it taken.
#[test]
fn unreadable_guard_literal_inequality_fails_open() -> Result<(), String> {
    let finding = classify_added_case(
        "def quote(name):\n    if name != \"\\x41\":\n        return 0\n    return 42\n",
        "from src.subject import quote\n\ndef test_quote():\n    assert quote(\"A\") == 42\n",
        4,
        "    return 42",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// A loop header that opens a multi-line string is masked as string text, so
// the walk would skip it and read the `if` before it as the guard (or the
// chain head of a `for`/`else`). The header is unreadable: fail open.
#[test]
fn loop_header_opening_a_multiline_string_fails_open() -> Result<(), String> {
    for (source, test_call, line, after) in [
        // for/else after an unrelated `if`: f(5) completes the loop and
        // enters the `else`.
        (
            "def f(xs, x):\n    if x > 0:\n        y = 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        pass\n    else:\n        return 2\n",
            "f([], 5)",
            7,
            "        return 2",
        ),
        // The loop body is not under the earlier `if`: f(-1) runs it.
        (
            "def f(x):\n    if x > 0:\n        return 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        return 2\n",
            "f(-1)",
            6,
            "        return 2",
        ),
        (
            "def f(x):\n    if x > 0:\n        return 1\n    while x < 0 and \"\"\"\n\"\"\":\n        return 2\n",
            "f(-1)",
            6,
            "        return 2",
        ),
    ] {
        let tests =
            format!("from src.subject import f\n\ndef test_f():\n    assert {test_call} == 2\n");
        let finding = classify_added_case(source, &tests, line, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

// A string-opening header written with a tab, no space or a parenthesized
// condition is still a header (#9919): the keyword boundary decides, not a
// required ASCII space after it.
#[test]
fn string_opening_header_with_any_keyword_boundary_fails_open() -> Result<(), String> {
    let prefix = "def f(x):\n    if x > 0:\n        return 1\n";
    let mut sources = Vec::new();
    for quote in ["\"\"\"", "'''"] {
        let string = format!("{quote}\na{quote}");
        for head in ["for s in ", "for\ts in ", "for(s)in"] {
            sources.push(format!(
                "{prefix}    {head}({string},):\n        return 42\n"
            ));
        }
        for gap in ["", "\t"] {
            for keyword in ["while", "if", "elif"] {
                sources.push(format!(
                    "{prefix}    {keyword}{gap}(x < 0 and {string}):\n        return 42\n"
                ));
            }
        }
    }
    for source in sources {
        let line = source
            .lines()
            .position(|text| text == "        return 42")
            .ok_or("fixture must contain the changed return")?
            + 1;
        let tests = "from src.subject import f\n\ndef test_f():\n    assert f(-1) == 42\n";
        let finding = classify_added_case(&source, tests, line, "        return 42")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

// #9186: an `is None` -> `not x` swap is weakly exposed only when every
// strong call is readable and leaves the two tests unseparated; every other
// shape keeps the existing verdict.
fn classify_truthiness_swap(
    source: &str,
    changed_line: usize,
    old_line: &str,
    new_line: &str,
    tests: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/lib.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), tests);
    classify_change_with_source(
        file,
        changed_line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "swap must produce a finding".to_string())
}

const SWAP_OLD: &str = "    if x is None:";
const SWAP_NEW: &str = "    if not x:";
const SWAP_SOURCE: &str = concat!(
    "def pick(x, d):\n    if not x:",
    "\n        return d\n    return x\n"
);

fn swap_class(tests: &str) -> Result<ExposureClass, String> {
    Ok(classify_truthiness_swap(SWAP_SOURCE, 2, SWAP_OLD, SWAP_NEW, tests)?.class)
}

#[test]
fn truthiness_swap_with_unseparated_literal_calls_is_weakly_exposed() -> Result<(), String> {
    for tests in [
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert pick(5, 3) == 5\n",
        // Keyword arguments in any order bind the same values.
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(d=3, x=None) == 3\n    assert pick(x=5, d=3) == 5\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::WeaklyExposed, "{tests}");
    }
    // A trailing comment on the changed line is not part of the condition.
    let finding = classify_truthiness_swap(
        SWAP_SOURCE,
        2,
        "    if x is None:  # none only",
        "    if not x:  # falsy",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn truthiness_swap_stays_exposed_when_a_call_separates_the_tests() -> Result<(), String> {
    for tests in [
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert pick(0, 3) == 3\n",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick('', 3) == 3\n",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(x=False, d=3) == 3\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn truthiness_swap_fails_open_on_unread_or_non_literal_calls() -> Result<(), String> {
    for tests in [
        // A star-args call binds no row.
        "from src.lib import pick\n\ndef test_pick():\n    args = (0, 3)\n    assert pick(None, 3) == 3\n    assert pick(*args) == 3\n",
        // A local argument is not a literal.
        "from src.lib import pick\n\ndef test_pick():\n    v = 0\n    assert pick(None, 3) == 3\n    assert pick(v, 3) == 3\n",
        // A parametrized case with a separating value.
        "import pytest\nfrom src.lib import pick\n\n@pytest.mark.parametrize(\"v\", [None, 0])\ndef test_pick(v):\n    assert pick(v, 3) == 3\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn truthiness_swap_fails_open_when_the_owner_is_reached_indirectly() -> Result<(), String> {
    for tests in [
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert list(map(pick, [0], [3])) == [3]\n",
        "from src.lib import pick\n\ndef w(v):\n    return pick(v, 3)\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert w(0) == 3\n",
        "from src.lib import pick\n\ndef test_pick():\n    alias = pick\n    assert pick(None, 3) == 3\n    assert alias(0, 3) == 3\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn truthiness_swap_fails_open_when_the_owner_may_rebind_the_parameter() -> Result<(), String> {
    for source in [
        // An inline `if` body assigns the parameter before the swap.
        concat!(
            "def pick(x, d, flag):\n    if flag: x = 0\n    if not x:",
            "\n        return d\n    return x\n"
        ),
        concat!(
            "def pick(x, d, flag):\n    if flag:\n        x = 0\n    if not x:",
            "\n        return d\n    return x\n"
        ),
        concat!(
            "def pick(x, d, flag):\n    if flag: pass\n    else: x = 0\n    if not x:",
            "\n        return d\n    return x\n"
        ),
        concat!(
            "def pick(x, d, flag):\n    flag = 1; x = 0\n    if not x:",
            "\n        return d\n    return x\n"
        ),
    ] {
        let line = source
            .lines()
            .position(|line| line == SWAP_NEW)
            .map(|index| index + 1)
            .ok_or_else(|| format!("no swap line in {source}"))?;
        let finding = classify_truthiness_swap(
            source,
            line,
            SWAP_OLD,
            SWAP_NEW,
            "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3, True) == 3\n",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

const NL: &str = "\n";

fn swap_with_prefix(prefix: &str) -> Result<ExposureClass, String> {
    // `~` stands for a line break after a colon.
    let prefix = prefix.replace('~', "\n");
    let source =
        format!("def pick(x, d, flag):\n{prefix}    if not x:{NL}        return d\n    return x\n");
    let line = source
        .lines()
        .position(|line| line == SWAP_NEW)
        .map(|index| index + 1)
        .ok_or_else(|| format!("no swap line in {source}"))?;
    Ok(classify_truthiness_swap(
        &source,
        line,
        SWAP_OLD,
        SWAP_NEW,
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3, True) == 3\n",
    )?
    .class)
}

// Closed allow-list: the parameter may appear in the owner body only on the
// changed line or in a plain read statement; any other mention keeps exposed.
#[test]
fn truthiness_swap_refuses_every_parameter_binding_shape() -> Result<(), String> {
    // The builder itself demotes when nothing mentions the parameter.
    for prefix in ["", "    y = 1\n"] {
        assert_eq!(
            swap_with_prefix(prefix)?,
            ExposureClass::WeaklyExposed,
            "{prefix:?}"
        );
    }
    for prefix in [
        "    (a, x) = d\n",
        "    [a, x] = d\n",
        "    (x) = d\n",
        "    a, x = d\n",
        "    x \\\n        = d\n",
        "    locals()['x'] = d\n",
        "    match d:~        case x:~            pass\n",
        "    async def g():~        async for x in d:~            pass\n",
        "    def inner(x):\n        return x\n",
        "    ys = [x for x in d]\n",
        "    import x\n",
        "    def x():\n        pass\n",
        "    for x in d:~        pass\n",
        "    with d as x:~        pass\n",
        "    if (x := d):\n        pass\n",
        // A fullwidth letter NFKC-normalizes to the parameter name.
        "    \u{ff58} = d\n",
        // An f-string defeats the naive comment and quote tracking.
        "    s = f'{d}'\n",
        "    print(rf\"{d!r}\")\n",
    ] {
        assert_eq!(
            swap_with_prefix(prefix)?,
            ExposureClass::Exposed,
            "{prefix:?}"
        );
    }
    Ok(())
}

// An attribute-call helper can forward a separating literal to the owner.
#[test]
fn truthiness_swap_fails_open_on_attribute_call_helpers() -> Result<(), String> {
    for tests in [
        "import helpers\nfrom src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert helpers.run(0) == 3\n",
        "from src.lib import pick\n\nclass TestPick:\n    def helper(self, v):\n        return pick(v, 3)\n\n    def test_pick(self):\n        assert pick(None, 3) == 3\n        assert self.helper(0) == 3\n",
        "from src.lib import pick\n\nclass TestPick:\n    def test_pick(self):\n        assert pick(None, 3) == 3\n        self.check(0)\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

// The changed line is itself a plain read: an assignment holding the swapped
// condition rebinds the parameter on the next loop iteration.
#[test]
fn truthiness_swap_refuses_a_changed_line_that_assigns_the_parameter() -> Result<(), String> {
    let source = "def pick(x, items):\n    for _ in items:\n        x = items if not x else x\n    return x\n";
    let finding = classify_truthiness_swap(
        source,
        3,
        "        x = items if x is None else x",
        "        x = items if not x else x",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, [1]) == [1]\n",
    )?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// An owner call inside an f-string, through a receiver alias, or shown by an
// owner docstring doctest is not read by the call rows: keep exposed.
#[test]
fn truthiness_swap_fails_open_on_fstring_alias_and_doctest_reach() -> Result<(), String> {
    for tests in [
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert f\"{pick(0, 3)}\" == '3'\n",
        "import src.lib\n\ndef test_pick():\n    m = src.lib\n    assert src.lib.pick(None, 3) == 3\n    assert m.pick(0, 3) == 3\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    // A nested owner call is an input the rows do not bind: pick(0, 7) is
    // 0 before the swap and 7 after it.
    assert_eq!(
        swap_class(
            "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, pick(0, 7)) == 7\n"
        )?,
        ExposureClass::Exposed
    );
    let source = concat!(
        "def pick(x, d):\n    \"\"\">>> pick(0, 3)\n    3\n    \"\"\"\n    if not x:",
        "\n        return d\n    return x\n"
    );
    let finding = classify_truthiness_swap(
        source,
        5,
        SWAP_OLD,
        SWAP_NEW,
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// Calls that hide a separating input: a helper named `assert_*`, a callee
// that is a subscript or a call result, and non-ASCII identifier letters.
#[test]
fn truthiness_swap_fails_open_on_assert_named_helpers_and_result_callees() -> Result<(), String> {
    for tests in [
        "from src.lib import pick\nfrom helpers import assert_pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert_pick(0, 3)\n",
        "from src.lib import pick\n\nRUNNERS = [lambda v: pick(v, 3)]\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert RUNNERS[0](0) == 3\n",
        "from src.lib import pick\n\ndef make():\n    return pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    assert make()(0, 3) == 3\n",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n    \u{ff56} = 0\n    assert pick(\u{ff56}, 3) == 3\n",
    ] {
        assert_eq!(swap_class(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn truthiness_swap_fails_open_on_a_separating_default_or_a_branch_value_edit() -> Result<(), String>
{
    // The omitted argument takes the default `0`, a falsy non-None value.
    let source = concat!(
        "def pick(x=0, d=3):\n    if not x:",
        "\n        return d\n    return x\n"
    );
    let finding = classify_truthiness_swap(
        source,
        2,
        SWAP_OLD,
        SWAP_NEW,
        "from src.lib import pick\n\ndef test_pick():\n    assert pick() == 3\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The swap also moves a branch value on the same line.
    let source = "def pick(x, d):\n    return d if not x else 1\n";
    let finding = classify_truthiness_swap(
        source,
        2,
        "    return d if x is None else x",
        "    return d if not x else 1",
        "from src.lib import pick\n\ndef test_pick():\n    assert pick(None, 3) == 3\n",
    )?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

const OBJECT_BASE_TESTS: &str =
    "from src.subject import Box\n\ndef test_double():\n    assert Box(2).double() == 4\n";

// #11888 hardening: a class-header lookalike inside a multi-line string (or an
// unlexable file) is data, so it keeps its probe; a real header does not.
#[test]
fn a_class_header_lookalike_inside_a_multiline_string_keeps_its_probe() {
    let source = "class Box:\n    def double(self):\n        return self.value * 2\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), OBJECT_BASE_TESTS);
    for in_string in [false, true] {
        let no_behavior = super::PythonNoBehaviorContext {
            new_line_in_multiline_string: in_string,
            ..Default::default()
        };
        let finding = super::classify_change_full(
            file,
            1,
            "class Box:",
            Some("class Box(object):"),
            &owners,
            &tests,
            no_behavior,
            None,
            None,
            None,
        );
        assert_eq!(finding.is_none(), !in_string, "in_string={in_string}");
    }
}

// Pinned shapes the object-base allow-list must not widen to.
#[test]
fn object_base_class_change_pins_type_params_keywords_and_header_shapes() {
    use super::super::no_behavior::is_annotation_only_def_change as noop;
    assert!(noop("    class Inner(object):", "    class Inner:"));
    assert!(noop("class A[T](object):", "class A[T]:"));
    assert!(!noop("class A[T](object):", "class A[U]:"));
    assert!(!noop("class A[T](object):", "class A:"));
    assert!(!noop("class Box(object): pass", "class Box: pass"));
    assert!(!noop("class Box(object,", "class Box("));
    assert!(!noop(
        "class Box(object, metaclass=Meta):",
        "class Box(metaclass=Meta):"
    ));
    assert!(!noop(
        "class Box(object, flag=True):",
        "class Box(flag=True):"
    ));
    assert!(!noop("class Box(Base, object):", "class Box(Base):"));
    assert!(!noop("class Box(object):", "class Box(Base):"));
    // Indentation mismatch is a moved statement: the classify guard refuses it.
    let source = "class Box:\n    def double(self):\n        return 1\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), OBJECT_BASE_TESTS);
    assert!(
        classify_change_with_old(
            file,
            1,
            "    class Box:",
            Some("class Box(object):"),
            &owners,
            &tests
        )
        .is_some()
    );
}

/// Producer-wide invariant: every committed Python preview finding in the
/// fixture goldens carries a non-empty `confidence_basis` and a
/// `confidence_why_capped` line (#12419 / RIPR-SPEC-0026).
#[test]
fn every_python_preview_finding_in_the_goldens_has_a_confidence_basis() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut checked = 0usize;
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())? {
        let path = entry
            .map_err(|e| e.to_string())?
            .path()
            .join("expected/check.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        for finding in value["findings"].as_array().into_iter().flatten() {
            if finding["language"].as_str() != Some("python") {
                continue;
            }
            checked += 1;
            let has_basis = finding["confidence_basis"]
                .as_array()
                .is_some_and(|basis| !basis.is_empty());
            if !has_basis || finding["confidence_why_capped"].as_str().is_none() {
                missing.push(format!("{} {}", path.display(), finding["id"]));
            }
        }
    }
    assert!(
        checked > 20,
        "expected many Python golden findings, saw {checked}"
    );
    assert!(missing.is_empty(), "findings without a basis: {missing:#?}");
    Ok(())
}

#[test]
fn assertion_helper_field_exposed_row_carries_preview_adapter_basis_only() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/python_assertion_helper_field/expected/check.json");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let finding = &value["findings"][0];
    assert_eq!(finding["classification"], "exposed");
    assert_eq!(finding["confidence"], 0.6);
    let codes: Vec<&str> = finding["confidence_basis"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["code"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        codes,
        vec![
            "preview_stages_not_modeled",
            "syntax_first_no_type_resolution"
        ]
    );
    let why = finding["confidence_why_capped"]
        .as_str()
        .ok_or("missing confidence_why_capped")?;
    assert!(
        why.contains("infection/propagation not modeled (Python)"),
        "{why}"
    );
    assert!(why.contains("not on the same scale as Rust"), "{why}");
    Ok(())
}

#[test]
fn loop_boundary_unrelated_scalar_argument_does_not_make_infection_known() -> Result<(), String> {
    let source = "def largest(xs, unused):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for body in [
        "assert largest([1, 5, 3], 0) == 5",
        "assert largest([5, 5], -1) == 5",
        "result = largest([1, 5, 3], 0)\n    assert result == 5",
    ] {
        let test = format!("from src.subject import largest\n\ndef test_largest():\n    {body}\n");
        let finding = classify_edit_case(
            source,
            &test,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{body}: {finding:?}"
        );
        assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_extra_argument_does_not_hide_identity_or_other_bodies() -> Result<(), String> {
    let source = "def largest(xs, unused):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key): self.key = key\n    def __gt__(self, other): return self.key > other.key\n    def __ge__(self, other): return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([1, 5, 3], 0) == 5\n    assert largest([first, second], 0) is first\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let different_body =
        source.replace("            best = x\n", "            best = x + unused\n");
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3], 2) == 7\n";
    let finding = classify_edit_case(
        &different_body,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let string_input = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3], 'ignored') == 5\n";
    let finding = classify_edit_case(
        source,
        string_input,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let positional_source =
        source.replace("def largest(xs, unused):", "def largest(xs, unused, /):");
    let keyword_input = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3], unused=0) == 5\n";
    let finding = classify_edit_case(
        &positional_source,
        keyword_input,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_unused_default_or_keyword_is_unknown_only_when_literal() -> Result<(), String> {
    let template = "def largest(xs, unused):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for (signature, call) in [
        ("xs, unused=0", "largest([1, 5, 3])"),
        ("xs, *, unused=0", "largest([1, 5, 3])"),
        ("xs, *, unused", "largest([1, 5, 3], unused=0)"),
        ("xs, unused", "largest([1, 5, 3], unused=-1)"),
    ] {
        let source = template.replace("xs, unused", signature);
        let test = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert {call} == 5\n"
        );
        let finding = classify_edit_case(
            &source,
            &test,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{call}: {finding:?}"
        );
        assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    let source = template.replace("xs, unused", "xs, unused=side_effect()");
    let test = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        &source,
        test,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let explicit = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3], unused=0) == 5\n";
    let finding = classify_edit_case(
        &source,
        explicit,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let first_default = template.replace("xs, unused", "xs=side_effect(), unused=0");
    let finding = classify_edit_case(
        &first_default,
        test,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let tests = "import src.subject as subject\n\ndef test_largest():\n    subject.largest = lambda xs, unused=0: 5\n    assert subject.largest([1, 5, 3], unused=0) == 5\n";
    let finding = classify_edit_case(
        template,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    let equality = "def select(xs, unused=0):\n    best = 0\n    for x in xs:\n        if x >= best:\n            return 1\n    return 0\n";
    let test =
        "from src.subject import select\n\ndef test_select():\n    assert select([0]) == 1\n";
    let finding = classify_edit_case(
        equality,
        test,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let default_source = template.replace("xs, unused", "xs, unused=0");
    let identity = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key): self.key = key\n    def __gt__(self, other): return self.key > other.key\n    def __ge__(self, other): return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([1, 5, 3]) == 5\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(
        &default_source,
        identity,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_boundary_integer_list_is_infection_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for input in ["[1, 5, 3]", "[5, 5]"] {
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest({input}) == 5\n"
        );
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
        assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_string_float_and_bool_pins_are_infection_unknown() -> Result<(), String> {
    // Equal elements compare equal under `==` against any of these literals,
    // so a value pin cannot tell which of two equal elements was selected.
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for body in [
        "assert largest(['b', 'a', 'b']) == 'b'",
        "assert largest([1.5, -2.5, 1.5]) == 1.5",
        "assert largest([False, True]) == True",
        "assert largest([1, True, 1.0]) == 1",
        "result = largest(['pear', 'apple'])\n    assert result == 'pear'",
    ] {
        let tests = format!("from src.subject import largest\n\ndef test_largest():\n    {body}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{body}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_non_literal_elements_or_pins_keep_prior_class() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for body in [
        // `None` is not an ordered literal.
        "assert largest([None, None]) == None",
        // A container element is outside the literal rule.
        "assert largest([(1, 'a'), (1, 'b')]) == (1, 'b')",
        // Identity on literal inputs can still tell `>` from `>=`: on
        // `[1, True]`, only `>=` selects `True`.
        "assert largest([1, True]) is True",
        // Identity on equal strings can still tell `>` from `>=`.
        "first, second = 'ab' * 1, ''.join(['a', 'b'])\n    assert largest([first, second]) is first",
    ] {
        let tests = format!("from src.subject import largest\n\ndef test_largest():\n    {body}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_empty_input_none_pin_beside_a_value_pin_is_infection_unknown() -> Result<(), String>
{
    // An empty input never enters the loop, so `owner([]) is None` cannot
    // observe the changed comparison; beside a literal value pin the
    // selector still reads unresolved, in one test or in two.
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for tests in [
        "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n    assert largest([]) is None\n",
        "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n\ndef test_empty():\n    assert largest(()) == None\n",
    ] {
        let finding = classify_edit_case(
            source,
            tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{tests}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    // A `None` pin on a non-empty input, or an `is not None` check, is
    // outside the rule and keeps the prior class.
    for body in [
        "assert largest([1, 5, 3]) == 5\n    assert largest([None]) is None",
        "assert largest([1, 5, 3]) == 5\n    assert largest([]) is not None",
    ] {
        let tests = format!("from src.subject import largest\n\ndef test_largest():\n    {body}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_issue_repro_with_annotations_is_infection_unknown() -> Result<(), String> {
    // #12954's own repro: a generic annotated signature over the iterator
    // selector. The annotations do not change the closed body.
    let source = "from typing import TypeVar\nT = TypeVar('T')\n\ndef largest(xs: list[T]) -> T | None:\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest_of_three():\n    assert largest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        11,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_full_list_loop_from_the_first_element_is_infection_unknown() -> Result<(), String>
{
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    for (before, after, expected) in [
        ("        if x > best:", "        if x >= best:", 5),
        ("        if x < best:", "        if x <= best:", 1),
    ] {
        let source = source.replace("        if x >= best:", after);
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == {expected}\n"
        );
        let finding = classify_edit_case(&source, &tests, 4, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{before} -> {after}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_full_list_loop_keeps_identity_and_other_bodies() -> Result<(), String> {
    // Identity can tell `>` from `>=` on equal keys, so it keeps its class.
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    let identity = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key):\n        self.key = key\n    def __gt__(self, other):\n        return self.key > other.key\n    def __ge__(self, other):\n        return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(
        source,
        identity,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    // A loop over another sequence than the parameter is not the selector.
    let other = "def largest(xs, ys):\n    best = xs[0]\n    for x in ys:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3], [2]) == 2\n";
    let finding = classify_edit_case(
        other,
        tests,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_none_seeded_selector_is_infection_unknown() -> Result<(), String> {
    // `best = None` takes the first element through `best is None`, then
    // compares the rest like the `xs[0]` forms, so equal integers select an
    // equal value under either operator.
    let source = "def largest(xs):\n    best = None\n    for x in xs:\n        if best is None or x >= best:\n            best = x\n    return best\n";
    for (before, after, expected) in [
        (
            "        if best is None or x > best:",
            "        if best is None or x >= best:",
            5,
        ),
        (
            "        if best is None or x < best:",
            "        if best is None or x <= best:",
            1,
        ),
    ] {
        let source = source.replace("        if best is None or x >= best:", after);
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == {expected}\n"
        );
        let finding = classify_edit_case(&source, &tests, 4, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{before} -> {after}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_infinity_seeded_selector_is_infection_unknown() -> Result<(), String> {
    // `best = float("-inf")` (`"inf"` for a minimum) takes the first finite
    // element under either operator, then compares the rest like the `xs[0]`
    // forms, so equal integers select an equal value under either operator.
    for (seed, before, after, expected) in [
        (
            "    best = float(\"-inf\")",
            "        if x > best:",
            "        if x >= best:",
            5,
        ),
        (
            "    best = float('-inf')",
            "        if x >= best:",
            "        if x > best:",
            5,
        ),
        (
            "    best = float(\"inf\")",
            "        if x < best:",
            "        if x <= best:",
            1,
        ),
    ] {
        let source = format!(
            "def largest(xs):\n{seed}\n    for x in xs:\n{after}\n            best = x\n    return best\n"
        );
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == {expected}\n"
        );
        let finding = classify_edit_case(&source, &tests, 4, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{seed}: {before} -> {after}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_infinity_seed_needs_its_own_sign_and_shape() -> Result<(), String> {
    let edit = ("        if x > best:", "        if x >= best:");
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    for (label, source) in [
        // Shapes outside the matcher keep their prior reading: a maximum
        // seeded with `+inf`,
        (
            "wrong sign",
            "def largest(xs):\n    best = float(\"inf\")\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n",
        ),
        // a finite float seed, which can equal an element,
        (
            "finite seed",
            "def largest(xs):\n    best = float(\"0\")\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n",
        ),
        // and an infinity seed with a sliced loop that skips `xs[0]`.
        (
            "sliced loop",
            "def largest(xs):\n    best = float(\"-inf\")\n    for x in xs[1:]:\n        if x >= best:\n            best = x\n    return best\n",
        ),
        // A space inside the literal is not an infinity (`float("- inf")`
        // raises), so the seed line is matched exactly.
        (
            "spaced literal",
            "def largest(xs):\n    best = float(\"- inf\")\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n",
        ),
    ] {
        let finding = classify_edit_case(source, tests, 4, edit.0, edit.1)?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {finding:?}"
        );
    }
    // Identity still tells `>` from `>=` on equal keys.
    let source = "def largest(xs):\n    best = float(\"-inf\")\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    let identity = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key):\n        self.key = key\n    def __gt__(self, other):\n        return self.key > getattr(other, 'key', other)\n    def __ge__(self, other):\n        return self.key >= getattr(other, 'key', other)\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(source, identity, 4, edit.0, edit.1)?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "identity: {finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_math_infinity_seeded_selector_is_infection_unknown() -> Result<(), String> {
    // `best = -math.inf` (`math.inf` for a minimum) is the same seed as
    // `float("-inf")` when the module imports `math` once and never rebinds it.
    for (seed, before, after, expected, extra) in [
        (
            "    best = -math.inf",
            "        if x > best:",
            "        if x >= best:",
            5,
            "",
        ),
        (
            "    best = math.inf",
            "        if x <= best:",
            "        if x < best:",
            1,
            "",
        ),
        // Reading another attribute of `math` elsewhere is not a rebinding.
        (
            "    best = -math.inf",
            "        if x >= best:",
            "        if x > best:",
            5,
            "\n\ndef root(v):\n    return math.sqrt(v)\n",
        ),
    ] {
        let source = format!(
            "import math\n\ndef largest(xs):\n{seed}\n    for x in xs:\n{after}\n            best = x\n    return best\n{extra}"
        );
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == {expected}\n"
        );
        let finding = classify_edit_case(&source, &tests, 6, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{seed}: {before} -> {after}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_imported_inf_and_commented_seed_are_infection_unknown() -> Result<(), String> {
    // #12954 residual: `from math import inf` with `best = -inf` is the same
    // infinity seed as `-math.inf`, and a trailing comment on a recognised
    // seed line does not change the seed.
    for (source, before, after, expected, line) in [
        (
            "from math import inf\n\ndef largest(xs):\n    best = -inf\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n",
            "        if x > best:",
            "        if x >= best:",
            5,
            6,
        ),
        (
            "from math import inf\n\ndef largest(xs):\n    best = inf\n    for x in xs:\n        if x <= best:\n            best = x\n    return best\n",
            "        if x < best:",
            "        if x <= best:",
            1,
            6,
        ),
        (
            "def largest(xs):\n    best = float(\"-inf\")  # seed\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n",
            "        if x > best:",
            "        if x >= best:",
            5,
            4,
        ),
    ] {
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == {expected}\n"
        );
        let finding = classify_edit_case(source, &tests, line, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{source}: {before} -> {after}: {finding:?}"
        );
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_imported_inf_seed_needs_an_unrebound_import() -> Result<(), String> {
    let edit = ("        if x > best:", "        if x >= best:");
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    let selector = "    best = -inf\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    for (label, source, line) in [
        // Rebound after the import.
        (
            "rebound",
            format!("from math import inf\ninf = 0.0\n\ndef largest(xs):\n{selector}"),
            7,
        ),
        // Imported from somewhere else.
        (
            "other module",
            format!("from helpers import inf\n\ndef largest(xs):\n{selector}"),
            6,
        ),
        // Aliased import binds another name, not `inf`.
        (
            "aliased",
            format!("from math import inf as infinity\n\ndef largest(xs):\n{selector}"),
            6,
        ),
        // No import at all.
        ("no import", format!("def largest(xs):\n{selector}"), 4),
        // A relative import can bind a package-local `inf`, not the stdlib one.
        (
            "relative import",
            format!("from .math import inf\n\ndef largest(xs):\n{selector}"),
            6,
        ),
        // A namespace write replaces the imported binding.
        (
            "globals write",
            format!(
                "from math import inf\nglobals()[\"inf\"] = 0.0\n\ndef largest(xs):\n{selector}"
            ),
            7,
        ),
    ] {
        let finding = classify_edit_case(&source, tests, line, edit.0, edit.1)?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_math_infinity_seed_needs_an_unrebound_stdlib_math() -> Result<(), String> {
    let edit = ("        if x > best:", "        if x >= best:");
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    let selector = "def largest(xs):\n    best = -math.inf\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    for (label, prefix) in [
        // Without the import, or with `math` bound to something else, the
        // seed is not known to be an infinity.
        ("no import", "\n\n"),
        ("aliased import", "import numpy as math\n"),
        ("from import", "from mymod import math\n"),
        ("star import", "import math\nfrom mymod import *\n"),
        ("rebound name", "import math\nmath = object()\n"),
        ("patched attribute", "import math\nmath.inf = 3\n"),
        ("setattr", "import math\nsetattr(math, 'inf', 3)\n"),
        // A second name for the module, its namespace dict, or a by-name
        // lookup can each patch `inf` without naming `math.inf`.
        ("alias patch", "import math\nimport math as m\nm.inf = 3\n"),
        ("dict patch", "import math\nmath.__dict__['inf'] = 3\n"),
        (
            "sys.modules patch",
            "import math\nimport sys\nsys.modules['math'].inf = 3\n",
        ),
        (
            "conditional import",
            "try:\n    import math\nexcept ImportError:\n    pass\n",
        ),
    ] {
        let source = format!("{prefix}{selector}");
        let line = source
            .lines()
            .position(|text| text == edit.1)
            .map(|index| index + 1)
            .ok_or("condition line")?;
        let finding = classify_edit_case(&source, tests, line, edit.0, edit.1)?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {finding:?}"
        );
    }
    // A maximum seeded with `+math.inf` keeps its prior reading too.
    let source = "import math\n\ndef largest(xs):\n    best = math.inf\n    for x in xs:\n        if x >= best:\n            best = x\n    return best\n";
    let finding = classify_edit_case(source, tests, 6, edit.0, edit.1)?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "wrong sign: {finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_none_guard_needs_its_own_seed_and_shape() -> Result<(), String> {
    let edit = (
        "        if best is None or x > best:",
        "        if best is None or x >= best:",
    );
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    for (label, source) in [
        // Seeded from the list, the guard never holds, but the shape is not
        // the one the guard belongs to; it is left to the prior reading.
        (
            "xs[0] seed",
            "def largest(xs):\n    best = xs[0]\n    for x in xs:\n        if best is None or x >= best:\n            best = x\n    return best\n",
        ),
        // A guard on another name than the accumulator is a different test.
        (
            "guard on another name",
            "def largest(xs):\n    best = None\n    for x in xs:\n        if x is None or x >= best:\n            best = x\n    return best\n",
        ),
        // The guard spelled with `and` is not a selector at all.
        (
            "and instead of or",
            "def largest(xs):\n    best = None\n    for x in xs:\n        if best is None and x >= best:\n            best = x\n    return best\n",
        ),
        // The iterator form has its own seed; the guard does not belong there.
        (
            "iterator form",
            "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if best is None or x >= best:\n            best = x\n    return best\n",
        ),
    ] {
        let (before, after) = if label == "guard on another name" {
            (
                "        if x is None or x > best:",
                "        if x is None or x >= best:",
            )
        } else if label == "and instead of or" {
            (
                "        if best is None and x > best:",
                "        if best is None and x >= best:",
            )
        } else {
            edit
        };
        let line = if label == "iterator form" { 8 } else { 4 };
        let finding = classify_edit_case(source, tests, line, before, after)?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {finding:?}"
        );
    }
    // Identity still tells `>` from `>=` on equal keys.
    let source = "def largest(xs):\n    best = None\n    for x in xs:\n        if best is None or x >= best:\n            best = x\n    return best\n";
    let identity = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key):\n        self.key = key\n    def __gt__(self, other):\n        return self.key > other.key\n    def __ge__(self, other):\n        return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(source, identity, 4, edit.0, edit.1)?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "identity: {finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_edit_that_also_changes_the_rest_of_the_condition_keeps_prior_class()
-> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best or True:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_condition_with_a_further_conjunct_keeps_prior_class() -> Result<(), String> {
    // #15082 review: `xs.pop()` runs on different iterations once `>` reads
    // `>=`, so `largest([5, 5, 6, 0])` returns 5 before the edit and 6 after.
    // An integer pin distinguishes the two sides; the selector is not closed.
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs[1:]:\n        if x >= best and xs.pop():\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([5, 5, 6, 0]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        4,
        "        if x > best and xs.pop():",
        "        if x >= best and xs.pop():",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_unspaced_comparison_is_still_the_closed_selector() -> Result<(), String> {
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs[1:]:\n        if x>=best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest():\n    assert largest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        4,
        "        if x>best:",
        "        if x>=best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_identity_oracle_remains_unchanged() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key):\n        self.key = key\n    def __gt__(self, other):\n        return self.key > other.key\n    def __ge__(self, other):\n        return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_boundary_multiple_numeric_test_rows_remain_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_a():\n    assert largest([1, 5, 3]) == 5\n\ndef test_b():\n    assert largest([2, 7, 4]) == 7\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    assert_eq!(finding.related_tests.len(), 2);
    Ok(())
}

#[test]
fn loop_boundary_equality_can_distinguish_other_loop_bodies() -> Result<(), String> {
    let source = "def select(xs):\n    best = 0\n    for x in xs:\n        if x >= best:\n            return 1\n    return 0\n";
    let tests =
        "from src.subject import select\n\ndef test_select():\n    assert select([0]) == 1\n";
    let finding = classify_edit_case(
        source,
        tests,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_boundary_accepts_signed_inputs_reversed_equality_and_alias() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest as biggest\n\ndef test_largest():\n    assert -1 == biggest([-3, -1, -2])\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_numeric_tuple_and_discarded_call() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_a():\n    largest([9, 9])\n    assert largest((1, 5, 3)) == 5\n\ndef test_b():\n    assert largest([2, 7, 4]) == 7\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    assert_eq!(finding.related_tests.len(), 2);
    Ok(())
}

#[test]
fn loop_boundary_keeps_identity_assertion_alongside_numeric_pin() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let fixture = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key):\n        self.key = key\n    def __gt__(self, other):\n        return self.key > other.key\n    def __ge__(self, other):\n        return self.key >= other.key\n\n";
    for tests in [
        format!(
            "{fixture}def test_numeric():\n    assert largest([1, 5, 3]) == 5\n\ndef test_identity():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n"
        ),
        format!(
            "{fixture}def test_both():\n    first, second = Item(5), Item(5)\n    assert largest([1, 5, 3]) == 5\n    assert largest([first, second]) is first\n"
        ),
        format!(
            "{fixture}def test_both_reversed():\n    first, second = Item(5), Item(5)\n    assert largest([first, second]) is first\n    assert largest([1, 5, 3]) == 5\n"
        ),
    ] {
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    Ok(())
}

#[test]
fn loop_boundary_multiple_numeric_assertions_in_one_test_remain_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\ndef test_largest():\n    largest([8, 8])\n    assert largest([1, 5, 3]) == 5\n    assert 7 == largest((2, 7, 4))\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    assert_eq!(finding.ripr.infect.state, StageState::Unknown);
    assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    Ok(())
}

#[test]
fn loop_boundary_qualified_direct_call_is_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "import src.subject as subject\n\ndef test_largest():\n    assert subject.largest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn loop_boundary_same_line_numeric_assertions_are_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for assertion in [
        "assert largest([1, 5, 3]) == 5; assert largest([2, 7, 4]) == 7",
        "assert largest([1, 5, 3]) == 5 and largest([2, 7, 4]) == 7",
    ] {
        let tests =
            format!("from src.subject import largest\n\ndef test_largest():\n    {assertion}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_same_line_identity_keeps_prior_classification() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let fixture = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key): self.key = key\n    def __gt__(self, other): return self.key > other.key\n    def __ge__(self, other): return self.key >= other.key\n\n";
    for assertion in [
        "assert largest([1, 5, 3]) == 5; assert largest([first, second]) is first",
        "assert largest([1, 5, 3]) == 5 and largest([first, second]) is first",
    ] {
        let tests = format!(
            "{fixture}def test_largest():\n    first, second = Item(5), Item(5)\n    {assertion}\n"
        );
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_replaced_qualified_owner_does_not_use_value_pin() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for statements in [
        "subject.largest = lambda xs: 5\n    assert subject.largest([1, 5, 3]) == 5",
        "subject = fake\n    assert subject.largest([1, 5, 3]) == 5",
    ] {
        let tests =
            format!("import src.subject as subject\n\ndef test_largest():\n    {statements}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn loop_boundary_rebound_import_alias_does_not_use_value_pin() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest as biggest\n\ndef test_largest():\n    biggest = fake\n    assert biggest([1, 5, 3]) == 5\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn indexed_loop_boundary_numeric_inputs_are_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs[1:]:\n        if x >= best:\n            best = x\n    return best\n";
    for (imports, call) in [
        ("from src.subject import largest", "largest([1, 5, 3])"),
        ("from src.subject import largest", "largest([5, 5])"),
        (
            "import src.subject as subject",
            "subject.largest([1, 5, 3])",
        ),
    ] {
        let tests = format!("{imports}\n\ndef test_largest():\n    assert {call} == 5\n");
        let finding = classify_edit_case(
            source,
            &tests,
            4,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
        assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn indexed_loop_mixed_identity_retains_prior_classification() -> Result<(), String> {
    let source = "def largest(xs):\n    best = xs[0]\n    for x in xs[1:]:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key): self.key = key\n    def __gt__(self, other): return self.key > other.key\n    def __ge__(self, other): return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    assert largest([1, 5, 3]) == 5\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(
        source,
        tests,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn indexed_loop_refuses_changed_loop_body_and_equality_witness() -> Result<(), String> {
    let source = "def select(xs):\n    best = 0\n    for x in xs:\n        if x >= best:\n            return 1\n    return 0\n";
    let tests =
        "from src.subject import select\n\ndef test_select():\n    assert select([0]) == 1\n";
    let finding = classify_edit_case(
        source,
        tests,
        4,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn indirect_loop_boundary_direct_result_alias_is_unknown() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for assertion in ["assert result == 5", "assert 5 == result"] {
        let tests = format!(
            "from src.subject import largest\n\ndef test_largest():\n    result = largest([1, 5, 3])\n    {assertion}\n"
        );
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
        assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        assert!(finding.recommended_next_step.is_none(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn indirect_loop_boundary_does_not_borrow_an_earlier_tests_call() -> Result<(), String> {
    // #15082 review: both tests name their local `result`. The first test's
    // integer call must not stand in for the second test's call on objects
    // whose ordering and integer equality differ, which does tell `>` from
    // `>=`.
    let source = "class Item:\n    def __init__(self, key, tag):\n        self.key = key\n        self.tag = tag\n    def __gt__(self, other):\n        return self.key > other.key\n    def __ge__(self, other):\n        return self.key >= other.key\n    def __eq__(self, other):\n        return self.tag == other\n\n\ndef largest(xs):\n    best = xs[0]\n    for x in xs[1:]:\n        if x >= best:\n            best = x\n    return best\n";
    let numeric = "def test_numbers():\n    result = largest([1, 5, 3])\n    assert result == 5\n";
    let objects = "def test_items():\n    result = largest([Item(5, 1), Item(5, 2)])\n    assert result == 1\n";
    for (first, second) in [(numeric, objects), (objects, numeric)] {
        let tests = format!("from src.subject import Item, largest\n\n{first}\n{second}");
        let finding = classify_edit_case(
            source,
            &tests,
            16,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn indirect_loop_boundary_rebinding_and_discarded_call_are_not_witnesses() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for body in [
        "result = largest([1, 5, 3])\n    result = 5\n    assert result == 5",
        "largest([1, 5, 3])\n    result = 5\n    assert result == 5",
        "result = list(largest([1, 5, 3]))\n    assert result == 5",
    ] {
        let tests = format!("from src.subject import largest\n\ndef test_largest():\n    {body}\n");
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn indirect_loop_boundary_mixed_identity_preserves_prior_class() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let tests = "from src.subject import largest\n\nclass Item:\n    def __init__(self, key): self.key = key\n    def __gt__(self, other): return self.key > other.key\n    def __ge__(self, other): return self.key >= other.key\n\ndef test_largest():\n    first, second = Item(5), Item(5)\n    result = largest([1, 5, 3])\n    assert result == 5\n    assert largest([first, second]) is first\n";
    let finding = classify_edit_case(
        source,
        tests,
        8,
        "        if x > best:",
        "        if x >= best:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn indirect_loop_boundary_refuses_implicit_test_setup() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    for (prefix, callee) in [
        (
            "import pytest\nimport src.subject as subject\n\n@pytest.fixture(autouse=True)\ndef replace(monkeypatch):\n    monkeypatch.setattr(subject, 'largest', lambda xs: 5)\n",
            "subject.largest",
        ),
        (
            "from src.subject import largest\n\ndef setup_function():\n    patch_owner()\n",
            "largest",
        ),
    ] {
        let tests = format!(
            "{prefix}\ndef test_largest():\n    result = {callee}([1, 5, 3])\n    assert result == 5\n"
        );
        let extracted = extract_tests(Path::new("tests/test_subject.py"), &tests);
        let row = extracted
            .iter()
            .find(|test| test.name == "test_largest")
            .ok_or("test extraction failed")?;
        assert!(
            row.constant_rebinding.implicit_reach,
            "implicit setup must be recorded"
        );
        let finding = classify_edit_case(
            source,
            &tests,
            8,
            "        if x > best:",
            "        if x >= best:",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn indirect_loop_boundary_refuses_workspace_substitution_fact() -> Result<(), String> {
    let source = "def largest(xs):\n    it = iter(xs)\n    try:\n        best = next(it)\n    except StopIteration:\n        return None\n    for x in it:\n        if x >= best:\n            best = x\n    return best\n";
    let test = "from src.subject import largest\n\ndef test_largest():\n    result = largest([1, 5, 3])\n    assert result == 5\n";
    let file = Path::new("src/subject.py");
    for is_fixture_substitution in [true, false] {
        let owners = extract_owners(file, source);
        let mut tests = extract_tests(Path::new("tests/test_subject.py"), test);
        let row = tests.first_mut().ok_or("test extraction failed")?;
        if is_fixture_substitution {
            row.constant_rebinding.fixture_substitution = true;
        } else {
            row.constant_rebinding.implicit_reach = true;
        }
        let finding = classify_change_with_source(
            file,
            8,
            "        if x >= best:",
            Some("        if x > best:"),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or("missing finding")?;
        assert_ne!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn changed_range_withholds_equal_sums_and_unreadable_shapes() -> Result<(), String> {
    for (before_range, after_range, argument, update, exposed) in [
        (
            "range(0, n + 1, 2)",
            "range(0, n, 2)",
            "3",
            "acc += i",
            false,
        ),
        (
            "range(0, n + 1, 2)",
            "range(0, n, 2)",
            "4",
            "acc += i",
            true,
        ),
        (
            "range(n, -1, -1)",
            "range(n, 0, -1)",
            "0",
            "acc += i",
            false,
        ),
        ("range(1, n + 1)", "range(1, n)", "3", "acc += 0", false),
        ("range(1, n + 1)", "range(1, n)", "value", "acc += i", false),
        (
            "range(1, n + 1, 0)",
            "range(1, n, 0)",
            "3",
            "acc += i",
            false,
        ),
        ("range(1, n + 1)", "range(1, n * 2)", "3", "acc += i", false),
    ] {
        let before = format!("    for i in {before_range}:");
        let after = format!("    for i in {after_range}:");
        let source =
            format!("def sum_to(n):\n    acc = 0\n{after}\n        {update}\n    return acc\n");
        let tests = format!(
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to({argument}) == 6\n"
        );
        let finding = classify_range_case(&source, &tests, 3, &before, &after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{before_range} -> {after_range} at {argument}, {update}: {finding:?}"
        );
        if !exposed {
            assert_eq!(finding.class, ExposureClass::StaticUnknown);
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
            assert_eq!(
                finding.static_limit_kind,
                Some(crate::domain::StaticLimitKind::UnsupportedSyntax)
            );
        }
    }
    Ok(())
}

#[test]
fn changed_range_does_not_trust_rebound_inputs_or_a_shadowed_builtin() -> Result<(), String> {
    let before = "    for i in range(1, n + 1):";
    let after = "    for i in range(1, n):";
    for (prefix, body_prefix) in [("range = custom\n\n", ""), ("", "    n = 0\n")] {
        let source = format!(
            "{prefix}def sum_to(n):\n{body_prefix}    acc = 0\n{after}\n        acc += i\n    return acc\n"
        );
        let tests =
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to(3) == 6\n";
        let finding = classify_range_case(
            &source,
            tests,
            if prefix.is_empty() { 4 } else { 5 },
            before,
            after,
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{source}: {finding:?}"
        );
    }
    Ok(())
}

fn classify_range_case(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    assert_eq!(source.lines().nth(line - 1), Some(after));
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    assert_eq!(tests.len(), 1);
    super::classify_change_with_context(
        file,
        line,
        after,
        Some(before),
        &owners,
        &tests,
        super::PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(source),
    )
    .ok_or_else(|| "range edit must produce a finding".to_string())
}

#[test]
fn changed_range_credits_only_the_call_in_the_exact_pin() -> Result<(), String> {
    let before = "    for i in range(1, n + 1):";
    let after = "    for i in range(1, n):";
    let source =
        format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n");
    for (body, exposed) in [
        ("    sum_to(3)\n    assert sum_to(0) == 0", false),
        ("    sum_to(3); assert sum_to(0) == 0", false),
        ("    assert sum_to(0) == 0, sum_to(3)", false),
        ("    assert sum_to(sum_to(3)) == 0", false),
        ("    assert sum_to(0) == sum_to(3)", false),
        ("    sum_to(0)\n    assert sum_to(3) == 6", true),
        ("    assert 6 == sum_to(3)", true),
    ] {
        let tests = format!("from src.subject import sum_to\n\ndef test_sum():\n{body}\n");
        let finding = classify_range_case(&source, &tests, 3, before, after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{body}: {finding:?}"
        );
        if !exposed {
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
        }
    }
    for (body, exposed) in [
        (
            "        sum_to(3)\n        self.assertEqual(sum_to(0), 0)",
            false,
        ),
        ("        self.assertEqual(sum_to(3), 6)", true),
    ] {
        let tests = format!(
            "import unittest\nfrom src.subject import sum_to\n\nclass Checks(unittest.TestCase):\n    def test_sum(self):\n{body}\n"
        );
        let finding = classify_range_case(&source, &tests, 3, before, after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn changed_range_reconciles_executed_review_cases() -> Result<(), String> {
    for (before, after, line) in [
        (
            "    for i in range(1, n + 1):",
            "    for i in range(1, n):",
            3,
        ),
        (
            "    for i in (range(1, n + 1)):",
            "    for i in (range(1, n)):",
            3,
        ),
        (
            "    for i in iter(range(1, n + 1)):",
            "    for i in iter(range(1, n)):",
            3,
        ),
        ("        1, n + 1", "        1, n", 4),
    ] {
        let source = if line == 4 {
            format!(
                "def sum_to(n):\n    acc = 0\n    for i in range(\n{after}\n    ):\n        acc += i\n    return acc\n"
            )
        } else {
            format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n")
        };
        for (setup, argument, expected) in [
            ("", "0", "0"),
            ("", "3", "42"),
            ("", "3", "-6"),
            ("    module.range = lambda *args: []\n", "3", "0"),
            ("    module.range = lambda *args: []\n", "3", "6"),
        ] {
            let tests = format!(
                "import src.subject as module\nfrom src.subject import sum_to\n\ndef test_sum():\n{setup}    assert sum_to({argument}) == {expected}\n"
            );
            let finding = classify_range_case(&source, &tests, line, before, after)?;
            assert_ne!(
                finding.class,
                ExposureClass::Exposed,
                "{before} / {tests}: {finding:?}"
            );
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
            assert_ne!(finding.class, ExposureClass::WeaklyExposed);
        }
        for write in [
            "module.range = lambda *args: []",
            "setattr(module, 'range', lambda *args: [])",
        ] {
            let tests = format!(
                "import src.subject as module\nfrom src.subject import sum_to\n{write}\n\ndef test_sum():\n    assert sum_to(3) == 6\n"
            );
            let finding = classify_range_case(&source, &tests, line, before, after)?;
            assert_ne!(
                finding.class,
                ExposureClass::Exposed,
                "module write {write}: {finding:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn changed_range_requires_a_test_that_can_reach_and_pass_its_pin() -> Result<(), String> {
    let before = "    for i in range(1, n + 1):";
    let after = "    for i in range(1, n):";
    let source =
        format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n");
    for (body, exposed) in [
        ("    assert False\n    assert sum_to(3) == 6", false),
        ("    assert sum_to(3) == 6\n    assert False", false),
        ("    raise RuntimeError()\n    assert sum_to(3) == 6", false),
        ("    sum_to('bad')\n    assert sum_to(3) == 6", false),
        ("    a, b = []\n    assert sum_to(3) == 6", false),
        ("    value = 3\n    assert sum_to(value) == 6", true),
        ("    assert sum_to(3) == 3", true),
        ("    assert sum_to(3) == +6", true),
        ("    assert sum_to(3, 4) == 6", false),
        ("    assert sum_to(3, bogus=0) == 6", false),
        ("    assert sum_to(3, n=3) == 6", false),
        ("    sum_to(3, 4)\n    assert sum_to(3) == 6", false),
        ("    sum_to(3, bogus=0)\n    assert sum_to(3) == 6", false),
    ] {
        let tests = format!("from src.subject import sum_to\n\ndef test_sum():\n{body}\n");
        let finding = classify_range_case(&source, &tests, 3, before, after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn changed_range_requires_an_unchanged_old_body_and_catches_old_wrappers() -> Result<(), String> {
    let after = "    for i in range(1, n):";
    let source =
        format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n");
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to(3) == 6\n",
    );
    let finding = super::classify_change_with_context(
        file,
        3,
        after,
        Some("    for i in range(1, n + 1):"),
        &owners,
        &tests,
        super::PythonNoBehaviorContext::default(),
        Some(&source),
    )
    .ok_or("range replacement must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    for (signature, call, exposed) in [
        ("n, unused", "3", false),
        ("n, unused", "3, 0", true),
        ("n, unused", "3, missing_name", false),
        ("n=3", "", true),
        ("n, *, unused", "3", false),
        ("n, *, unused", "3, unused=0", true),
        ("n, /", "n=3", false),
        ("n=1 / 0", "3", false),
        ("n: missing_type", "3", false),
        ("n, *unused: missing()", "3", false),
        ("n, **unused: missing()", "3", false),
        ("n, *unused", "3", true),
        ("n, **unused", "3", true),
    ] {
        let source = format!(
            "def sum_to({signature}):\n    acc = 0\n{after}\n        acc += i\n    return acc\n"
        );
        let tests = format!(
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to({call}) == 6\n"
        );
        let finding =
            classify_range_case(&source, &tests, 3, "    for i in range(1, n + 1):", after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "signature {signature}, call {call}: {finding:?}"
        );
    }
    let wrapped_before = "    for i in iter(range(1, n + 1)):";
    let conditional_after = "    if n > 0:";
    let source = format!(
        "def sum_to(n):\n    acc = 0\n{conditional_after}\n        acc += n\n    return acc\n"
    );
    let tests = "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to(0) == 0\n";
    let finding = classify_range_case(&source, tests, 3, wrapped_before, conditional_after)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    let old_opening = "    for i in iter(range(";
    let new_opening = "    if any(range(";
    let source = format!(
        "def sum_to(n):\n    acc = 0\n{new_opening}\n        n)):\n        acc += n\n    return acc\n"
    );
    let finding = classify_range_case(&source, tests, 3, old_opening, new_opening)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "old multiline header: {finding:?}"
    );
    Ok(())
}

#[test]
fn changed_range_preserves_integer_types_before_offset_normalization() -> Result<(), String> {
    for (prefix, signature, bound, call, setup, expected, exposed) in [
        ("", "n", "n", "3.0", "", 6, false),
        ("", "n", "n", "n=3.0", "", 6, false),
        ("", "n", "n", "n=3", "", 6, true),
        ("", "n", "n", "3.5", "", 6, false),
        ("", "n", "n", "3", "", 6, true),
        ("", "n", "n", "value", "    value = 3.0\n", 6, false),
        ("", "n=3.0", "n", "", "", 6, false),
        ("", "n=3", "n", "", "", 6, true),
        ("VALUE = 3.0\n", "n", "n", "VALUE", "", 6, false),
        ("VALUE = 3\n", "n", "n", "VALUE", "", 6, true),
        ("LIMIT = 3.0\n", "n", "LIMIT", "3", "", 6, false),
        ("LIMIT = 3\n", "n", "LIMIT", "3", "", 6, true),
        ("", "n", "3.0", "3", "", 6, false),
        ("", "n", "3", "3", "", 6, true),
        ("", "n", "n", "3", "    sum_to(3.0)\n", 6, false),
        ("", "n", "n", "3", "    sum_to(3)\n", 6, true),
        ("", "n, unused=3.0", "n", "3", "", 6, true),
        ("", "n, unused", "n", "3, 3.0", "", 6, true),
    ] {
        let before = format!("    for i in range({bound} + 1):");
        let after = format!("    for i in range({bound} + 2):");
        let source = format!(
            "{prefix}def sum_to({signature}):\n    acc = 0\n{after}\n        acc += i\n    return acc\n"
        );
        let tests = format!(
            "from src.subject import sum_to{}\n\ndef test_sum():\n{setup}    assert sum_to({call}) == {expected}\n",
            if prefix.starts_with("VALUE") {
                ", VALUE"
            } else {
                ""
            }
        );
        let finding =
            classify_range_case(&source, &tests, prefix.lines().count() + 3, &before, &after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{source}\n{tests}: {finding:?}"
        );
        if !exposed {
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
            assert_ne!(finding.class, ExposureClass::WeaklyExposed);
        }
    }
    // Integer input types are required in every position and on both sides.
    for (before, after, argument, expected, exposed) in [
        ("range(n + 0, 5)", "range(n + 1, 5)", "3.0", 7, false),
        ("range(n + 0, 5)", "range(n + 1, 5)", "3", 7, true),
        ("range(0, 5, n + 0)", "range(0, 5, n + 1)", "3.0", 3, false),
        ("range(0, 5, n + 0)", "range(0, 5, n + 1)", "3", 3, true),
        ("range(3.0 + 1)", "range(n + 2)", "3", 6, false),
        ("range(n + 1)", "range(3.0 + 2)", "3", 6, false),
        ("range(n * 1 + 1)", "range(n * 1 + 2)", "3", 6, false),
    ] {
        let before = format!("    for i in {before}:");
        let after = format!("    for i in {after}:");
        let source =
            format!("def sum_to(n):\n    acc = 0\n{after}\n        acc += i\n    return acc\n");
        let tests = format!(
            "from src.subject import sum_to\n\ndef test_sum():\n    assert sum_to({argument}) == {expected}\n"
        );
        let finding = classify_range_case(&source, &tests, 3, &before, &after)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{source}\n{tests}: {finding:?}"
        );
    }
    Ok(())
}

// #15294: a changed class-attribute string constant is exposed only when a
// related assertion carries a literal that the old text accepts and the new
// text rejects.
const LENGTH_SOURCE: &str = "class ValidationError(Exception):\n    pass\n\n\nclass Length:\n    message_max = \"Longer than the maximum length {max}.\"\n\n    def __init__(self, max=None):\n        self.max = max\n\n    def __call__(self, value):\n        if self.max is not None and len(value) > self.max:\n            raise ValidationError(self.message_max.format(max=self.max))\n        return value\n";
const LENGTH_OLD_LINE: &str = "    message_max = \"Longer than maximum length {max}.\"";
const LENGTH_NEW_LINE: &str = "    message_max = \"Longer than the maximum length {max}.\"";

fn classify_length_change(tests: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, LENGTH_SOURCE);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        6,
        LENGTH_NEW_LINE,
        Some(LENGTH_OLD_LINE),
        &owners,
        &tests,
        Some(LENGTH_SOURCE),
    )
    .ok_or_else(|| "class attribute change must produce a finding".to_string())
}

#[test]
fn class_attribute_text_change_unobserved_by_related_tests_is_weakly_exposed() -> Result<(), String>
{
    for tests in [
        // The repro: construct and call, never see the message.
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_ok():\n    assert Length(max=3)(\"abc\") == \"abc\"\n\ndef test_min():\n    with pytest.raises(ValidationError, match=\"Shorter than minimum length 2\"):\n        Length(max=3)(\"abcd\")\n",
        // A pattern naming only the unchanged prefix fits both texts.
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_long():\n    with pytest.raises(ValidationError, match=\"Longer than\"):\n        Length(max=1)(\"ab\")\n",
        // Regex syntax is unreadable and credits nothing.
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_long():\n    with pytest.raises(ValidationError, match=\"Longer.*length\"):\n        Length(max=1)(\"ab\")\n",
    ] {
        let finding = classify_length_change(tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}: {finding:?}"
        );
        assert!(
            missing_boundary(
                &finding,
                "class attribute `message_max` text \"Longer than the maximum length {max}.\""
            )
            .is_some(),
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn class_attribute_text_change_stays_exposed_when_an_assertion_pins_the_old_text()
-> Result<(), String> {
    for tests in [
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_long():\n    with pytest.raises(ValidationError, match=\"Longer than maximum length 1\"):\n        Length(max=1)(\"ab\")\n",
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_long():\n    with pytest.raises(ValidationError) as exc:\n        Length(max=1)(\"ab\")\n    assert str(exc.value) == \"Longer than maximum length 1.\"\n",
    ] {
        let finding = classify_length_change(tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn plain_method_return_change_keeps_exposed_beside_the_class_attribute_gate() -> Result<(), String>
{
    let source = "class Length:\n    message_max = \"Longer than maximum length {max}.\"\n\n    def clip(self, value):\n        return value[:2]\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "from src.subject import Length\n\ndef test_clip():\n    assert Length().clip(\"abcd\") == \"ab\"\n",
    );
    let finding = classify_change_with_source(
        file,
        5,
        "        return value[:2]",
        Some("        return value[:3]"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "method change must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #15294 review: a `.` in a `match=` pattern is a regex wildcard, and a
// literal outside an equality operand (a call input, an assert message, a
// `!=` operand, a fragment on `==`) cannot tell the old text from the new.
#[test]
fn class_attribute_text_change_ignores_wildcard_dots_and_non_operand_literals() -> Result<(), String>
{
    let source = "class Error(Exception):\n    pass\n\n\nclass Limit:\n    message = \"Value too long!\"\n\n    def check(self, value):\n        if len(value) > 3:\n            raise Error(self.message)\n        return value\n";
    let old_line = "    message = \"Value too long.\"";
    let new_line = "    message = \"Value too long!\"";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    for tests in [
        "import pytest\nfrom src.subject import Limit, Error\n\ndef test_long():\n    with pytest.raises(Error, match=\"too long.\"):\n        Limit().check(\"abcd\")\n",
        "from src.subject import Limit\n\ndef test_input():\n    assert Limit().check(\"too long.\") == \"abc\"\n",
        "from src.subject import Limit\n\ndef test_message():\n    assert Limit().check(\"abc\") == \"abc\", \"Value too long.\"\n",
        "from src.subject import Limit\n\ndef test_ne():\n    assert Limit().check(\"abc\") != \"too long.\"\n",
        // An equality must name the whole text; a fragment of it does not.
        "from src.subject import Limit\n\ndef test_eq_fragment():\n    assert Limit().check(\"abc\") == \"too long.\"\n",
        // Membership in a literal container compares nothing the owner made.
        "from src.subject import Limit\n\ndef test_in_tuple():\n    Limit().check(\"abc\")\n    assert \"too long.\" in (\"too long.\", \"x\")\n",
        // Two constants compare nothing the owner made.
        "from src.subject import Limit\n\ndef test_self():\n    Limit().check(\"abc\")\n    assert \"Value too long.\" == \"Value too long.\"\n",
    ] {
        let tests_facts = extract_tests(Path::new("tests/test_subject.py"), tests);
        let finding = classify_change_with_source(
            file,
            6,
            new_line,
            Some(old_line),
            &owners,
            &tests_facts,
            Some(source),
        )
        .ok_or_else(|| "class attribute change must produce a finding".to_string())?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    // Control: an equality on the old text pins the edit.
    let tests = "import pytest\nfrom src.subject import Limit, Error\n\ndef test_long():\n    with pytest.raises(Error) as exc:\n        Limit().check(\"abcd\")\n    assert str(exc.value) == \"Value too long.\"\n";
    let tests_facts = extract_tests(Path::new("tests/test_subject.py"), tests);
    let finding = classify_change_with_source(
        file,
        6,
        new_line,
        Some(old_line),
        &owners,
        &tests_facts,
        Some(source),
    )
    .ok_or_else(|| "class attribute change must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #15294 review: whole-text equality with a short message is exact, while a
// short fragment on `in` stays unread.
#[test]
fn class_attribute_short_text_pins_only_through_whole_equality() -> Result<(), String> {
    let source = "class Error(Exception):\n    pass\n\n\nclass Gate:\n    message = \"NO\"\n\n    def check(self, value):\n        if not value:\n            raise Error(self.message)\n        return value\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    for (tests, expected) in [
        (
            "import pytest\nfrom src.subject import Gate, Error\n\ndef test_no():\n    with pytest.raises(Error) as exc:\n        Gate().check(0)\n    assert str(exc.value) == \"OK\"\n",
            ExposureClass::Exposed,
        ),
        (
            "import pytest\nfrom src.subject import Gate, Error\n\ndef test_no():\n    with pytest.raises(Error) as exc:\n        Gate().check(0)\n    assert \"OK\" in str(exc.value)\n",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let tests_facts = extract_tests(Path::new("tests/test_subject.py"), tests);
        let finding = classify_change_with_source(
            file,
            6,
            "    message = \"NO\"",
            Some("    message = \"OK\""),
            &owners,
            &tests_facts,
            Some(source),
        )
        .ok_or_else(|| "class attribute change must produce a finding".to_string())?;
        assert_eq!(finding.class, expected, "{tests}: {finding:?}");
    }
    Ok(())
}

// #15294 review: a new text made only of placeholders can render as the old
// text, so an equality on the old text does not tell them apart.
#[test]
fn class_attribute_placeholder_only_new_text_rejects_nothing() -> Result<(), String> {
    let source = "class Error(Exception):\n    pass\n\n\nclass Gate:\n    message = \"{word}\"\n\n    def check(self, value):\n        if not value:\n            raise Error(self.message.format(word=\"OK\"))\n        return value\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom src.subject import Gate, Error\n\ndef test_no():\n    with pytest.raises(Error) as exc:\n        Gate().check(0)\n    assert str(exc.value) == \"OK\"\n",
    );
    let finding = classify_change_with_source(
        file,
        6,
        "    message = \"{word}\"",
        Some("    message = \"OK\""),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "class attribute change must produce a finding".to_string())?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// #15646: the gate reads whole assertion statements and every operand an
// `and` requires, so a comparison spanning several lines or sitting beside
// another conjunct pins the old text. An `or`, a negation, a call input and
// an assert message still pin nothing.
#[test]
fn class_attribute_text_change_reads_required_message_comparisons() -> Result<(), String> {
    let common =
        "import pytest\nfrom src.subject import Length, ValidationError\n\ndef test_long():\n    ";
    let raises = "with pytest.raises(ValidationError) as exc:\n        Length(max=1)(\"ab\")\n    ";
    let mut mismatches = Vec::new();
    for (case, setup, assertion, should_expose) in [
        (
            "single_line",
            raises,
            "assert str(exc.value) == \"Longer than maximum length 1.\"",
            true,
        ),
        (
            "multiline",
            raises,
            "assert str(\n        exc.value\n    ) == \"Longer than maximum length 1.\"",
            true,
        ),
        (
            "parenthesized_multiline",
            raises,
            "assert (\n        str(exc.value)\n        == \"Longer than maximum length 1.\"\n    )",
            true,
        ),
        (
            "conjunction",
            raises,
            "assert len(exc.value.args) == 1 and str(exc.value) == \"Longer than maximum length 1.\"",
            true,
        ),
        (
            "multiline_conjunction",
            raises,
            "assert (\n        len(exc.value.args) == 1\n        and str(exc.value) == \"Longer than maximum length 1.\"\n    )",
            true,
        ),
        (
            "conjunct_membership",
            "",
            "assert Length(max=3)(\"abc\") == \"abc\" and \"than maximum\" in Length.message_max",
            true,
        ),
        (
            "conjunct_other_text",
            raises,
            "assert len(exc.value.args) == 1 and str(exc.value) == \"Shorter than minimum length 1.\"",
            false,
        ),
        (
            "conjunct_after_mutation",
            raises,
            "assert setattr(exc.value, \"args\", (\"Longer than maximum length 1.\",)) is None and str(exc.value) == \"Longer than maximum length 1.\"",
            false,
        ),
        (
            "disjunction",
            raises,
            "assert len(exc.value.args) == 1 or str(exc.value) == \"Longer than maximum length 1.\"",
            false,
        ),
        (
            "negation",
            raises,
            "assert not (len(exc.value.args) == 0 and str(exc.value) == \"Longer than maximum length 1.\")",
            false,
        ),
        (
            "negated_conjunct",
            raises,
            "assert len(exc.value.args) == 1 and str(exc.value) != \"Longer than maximum length 1.\"",
            false,
        ),
        (
            "call_input",
            raises,
            "assert str(exc.value).count(\"Longer than maximum length 1.\") in (0, 1)",
            false,
        ),
        (
            "assert_message",
            raises,
            "assert len(exc.value.args) == 1, \"Longer than maximum length 1.\"",
            false,
        ),
        (
            "construction",
            "",
            "assert Length(max=3)(\"abc\") == \"abc\"",
            false,
        ),
    ] {
        let tests = format!("{common}{setup}{assertion}\n");
        let finding = classify_length_change(&tests)?;
        if (finding.class == ExposureClass::Exposed) != should_expose {
            mismatches.push(format!("{case}: {finding:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}

// #15646: a literal pins the changed text only through an operand tied to the
// changed attribute, the owner class or an error the test catches. The same
// literal compared with any other value pins nothing, and the reason names
// the operand.
#[test]
fn class_attribute_text_literal_pins_only_through_a_tied_operand() -> Result<(), String> {
    // `test_ok` observes the owner's output, so the class turns on the
    // text gate alone rather than on the orthogonal-oracle refusal.
    let common = "import pytest\nfrom src.subject import Length, ValidationError\n\ndef describe():\n    return \"Longer than maximum length 1.\"\n\ndef test_ok():\n    assert Length(max=3)(\"abc\") == \"abc\"\n\ndef test_long():\n    ";
    let raises = "with pytest.raises(ValidationError) as exc:\n        Length(max=1)(\"ab\")\n    ";
    let text = "\"Longer than maximum length 1.\"";
    // The membership cases use a fragment: the new text's placeholder could
    // still render the full sentence up to its final `.`, so the full
    // sentence does not read as rejected under a substring match.
    let fragment = "\"than maximum length\"";
    let mut mismatches = Vec::new();
    for (case, body, untied) in [
        // Tied: the caught error, a local bound from it, the attribute itself,
        // a value built from the owner class, and membership in the error.
        (
            "caught_error",
            format!("{raises}assert str(exc.value) == {text}"),
            None,
        ),
        (
            "local_from_caught_error",
            format!("{raises}message = str(exc.value)\n    assert message == {text}"),
            None,
        ),
        (
            "attribute_read",
            format!("{raises}assert Length.message_max == \"Longer than maximum length {{max}}.\""),
            None,
        ),
        (
            "built_from_the_owner",
            format!(
                "{raises}rendered = Length(max=1).message_max.format(max=1)\n    assert rendered == {text}"
            ),
            None,
        ),
        (
            "membership_in_caught_error",
            format!("{raises}assert {fragment} in str(exc.value)"),
            None,
        ),
        (
            "normalized_in_place",
            format!(
                "{raises}message = str(exc.value)\n    message = message.strip()\n    assert message == {text}"
            ),
            None,
        ),
        (
            "unpacked_from_the_attribute",
            format!(
                "{raises}actual, count = Length.message_max, 1\n    assert actual == \"Longer than maximum length {{max}}.\""
            ),
            None,
        ),
        // Unpacked beside the attribute, a self-reading literal, a loop or
        // walrus rebinding and an unpacked call result are not tied.
        (
            "unpacked_beside_the_attribute",
            format!(
                "{raises}actual, label = Length.message_max, {text}\n    assert label == {text}"
            ),
            Some("label"),
        ),
        (
            "literal_normalized_in_place",
            format!(
                "{raises}label = {text}\n    label = label.strip()\n    assert label == {text}"
            ),
            Some("label"),
        ),
        (
            "loop_target_shadows_the_error_text",
            format!(
                "{raises}message = str(exc.value)\n    for message in [{text}]:\n        assert message == {text}"
            ),
            Some("message"),
        ),
        (
            "walrus_rebinds_the_error_text",
            format!(
                "{raises}message = str(exc.value)\n    print(message := {text})\n    assert message == {text}"
            ),
            Some("message"),
        ),
        // A nested definition's parameter of the same name is not followed
        // into its scope, so the name fails closed everywhere in the test.
        (
            "nested_parameter_shares_the_name",
            format!(
                "{raises}message = str(exc.value)\n    def check(message):\n        return message\n    assert message == {text}"
            ),
            Some("message"),
        ),
        (
            "unpacked_call_result",
            format!("{raises}label, kind = pair(Length)\n    assert label == {text}"),
            Some("label"),
        ),
        // Not tied: a literal local, another function's result, a name
        // rebound away from the error, and membership in an unrelated text.
        (
            "literal_local",
            format!("label = {text}\n    {raises}assert label == {text}"),
            Some("label"),
        ),
        (
            "other_function_result",
            format!("{raises}assert describe() == {text}"),
            Some("describe()"),
        ),
        (
            "rebound_away_from_the_error",
            format!(
                "{raises}message = str(exc.value)\n    message = {text}\n    assert message == {text}"
            ),
            Some("message"),
        ),
        (
            "membership_in_an_unrelated_text",
            format!("page = describe()\n    {raises}assert {fragment} in page"),
            Some("page"),
        ),
    ] {
        let tests = format!("{common}{body}\n");
        let finding = classify_length_change(&tests)?;
        let reason = missing_boundary(
            &finding,
            "class attribute `message_max` text \"Longer than the maximum length {max}.\"",
        );
        let ok = match untied {
            None => finding.class == ExposureClass::Exposed,
            Some(operand) => {
                finding.class == ExposureClass::WeaklyExposed
                    && reason.is_some_and(|reason| {
                        reason
                            .contains(&format!("does not tie `{operand}` to `Length.message_max`"))
                    })
            }
        };
        if !ok {
            mismatches.push(format!("{case}: {finding:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}

// #15646: an empty new text has no placeholder, so it renders only as the
// empty string and an equality on the old text tells the two apart.
#[test]
fn class_attribute_empty_new_text_rejects_the_old_literal() -> Result<(), String> {
    let source = "class Error(Exception):\n    pass\n\n\nclass Gate:\n    message = \"\"\n\n    def check(self, value):\n        if not value:\n            raise Error(self.message)\n        return value\n";
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    for (assertion, exposed) in [
        ("assert str(exc.value) == \"OK\"", true),
        // A literal the old text never produced pins nothing.
        ("assert str(exc.value) != \"NO\"", false),
    ] {
        let tests = extract_tests(
            Path::new("tests/test_subject.py"),
            &format!(
                "import pytest\nfrom src.subject import Gate, Error\n\ndef test_no():\n    with pytest.raises(Error) as exc:\n        Gate().check(0)\n    {assertion}\n"
            ),
        );
        let finding = classify_change_with_source(
            file,
            6,
            "    message = \"\"",
            Some("    message = \"OK\""),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| "class attribute change must produce a finding".to_string())?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{assertion}: {finding:?}"
        );
    }
    Ok(())
}

// #15292: among related tests of equal relation and strength, one that
// passes a parameter the changed predicate reads by keyword leads the rows
// and the repair placement; a weaker test never leads a stronger one, and a
// change that reads no such parameter keeps the file order.
#[test]
fn related_rows_prefer_a_test_passing_the_changed_parameter_by_keyword() -> Result<(), String> {
    let source = "def expired(age, max_age=None):\n    if max_age is not None and age >= max_age:\n        raise ValueError(\"expired\")\n    return age\n";
    let file = Path::new("src/session.py");
    let owners = extract_owners(file, source);
    const HELPER_PLAIN: &str = "policy = make_policy(max_age=10)\n    assert expired(5) == 5";
    let first_row_with = |plain_test: &str, limit_test: &str, line: usize, new: &str, old: &str| {
        let mut tests = extract_tests(
            Path::new("tests/test_a_plain.py"),
            &format!("from src.session import expired\n\ndef test_plain():\n    {plain_test}\n"),
        );
        tests.extend(extract_tests(
            Path::new("tests/test_b_limit.py"),
            &format!("from src.session import expired\n\ndef test_limit():\n    {limit_test}\n"),
        ));
        classify_change_with_source(file, line, new, Some(old), &owners, &tests, Some(source))
            .ok_or_else(|| "the change must produce a finding".to_string())
            .map(|finding| {
                let suggested = finding
                    .evidence
                    .iter()
                    .find_map(|line| line.strip_prefix("suggested_test_name: "))
                    .map(str::to_string);
                (
                    finding.class,
                    finding.related_tests.first().map(|row| row.name.clone()),
                    suggested,
                )
            })
    };
    let first_row = |limit_test: &str, line: usize, new: &str, old: &str| {
        first_row_with("assert expired(5) == 5", limit_test, line, new, old)
    };
    let predicate_new = "    if max_age is not None and age >= max_age:";
    let predicate_old = "    if max_age is not None and age > max_age:";
    let keyword = "assert expired(5, max_age=10) == 5";
    // The keyword test leads although its file sorts second.
    assert_eq!(
        first_row(keyword, 2, predicate_new, predicate_old)?,
        (
            ExposureClass::WeaklyExposed,
            Some("test_limit".to_string()),
            Some("test_limit".to_string())
        )
    );
    // Passed positionally, the name is not on the call: file order stays.
    let (class, first, _) = first_row(
        "assert expired(5, 10) == 5",
        2,
        predicate_new,
        predicate_old,
    )?;
    assert_eq!(
        (class, first.as_deref()),
        (ExposureClass::WeaklyExposed, Some("test_plain"))
    );
    // A weaker oracle does not lead a stronger one for passing the keyword.
    let (_, first, _) = first_row(
        "assert expired(5, max_age=10)",
        2,
        predicate_new,
        predicate_old,
    )?;
    assert_eq!(first.as_deref(), Some("test_plain"));
    // A changed line that reads no parameter passed by keyword keeps file order.
    let (_, first, _) = first_row(
        keyword,
        3,
        "        raise ValueError(\"expired\")",
        "        raise ValueError(\"stale\")",
    )?;
    assert_eq!(first.as_deref(), Some("test_plain"));
    // The keyword on an unrelated call in the earlier file does not lead the
    // test that passes it to the owner.
    let (_, first, suggested) =
        first_row_with(HELPER_PLAIN, keyword, 2, predicate_new, predicate_old)?;
    assert_eq!(
        (first.as_deref(), suggested.as_deref()),
        (Some("test_limit"), Some("test_limit"))
    );
    // Alone, a forwarding call that passes the keyword still leads.
    let (_, first, _) = first_row_with(
        "assert expired(5) == 5",
        HELPER_PLAIN,
        2,
        predicate_new,
        predicate_old,
    )?;
    assert_eq!(first.as_deref(), Some("test_limit"));
    // An attribute spelled like the parameter is not the parameter.
    let (_, first, _) = first_row(
        keyword,
        2,
        "    if age >= policy.max_age:",
        "    if age > policy.max_age:",
    )?;
    assert_eq!(first.as_deref(), Some("test_plain"));
    Ok(())
}

const SPLAT_LENGTH_OWNER: &str = "def pad(items):\n    items = list(items)\n    if len(items) == 3:\n        return 'pair'\n    return 'other'\n";

fn classify_splat_length(source: &str, rows: &str, assertion: &str) -> Result<Finding, String> {
    let module = format!(
        "import pytest\nfrom src.subject import pad\n\n@pytest.mark.parametrize('args, expected', [{rows}])\ndef test_pad(args, expected):\n    {assertion}\n"
    );
    classify_splat_length_module(source, &module)
}

fn classify_splat_length_module(source: &str, module: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let (index, after) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(" == 3:"))
        .ok_or("expected changed guard")?;
    super::classify_change_with_context(
        file,
        index + 1,
        after,
        Some(&after.replace(" == 3:", " == 2:")),
        &extract_owners(file, source),
        &extract_tests(Path::new("tests/test_subject.py"), module),
        super::PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(source),
    )
    .ok_or_else(|| "expected a finding for the changed sequence length".to_string())
}

#[test]
fn parametrized_splat_length_requires_a_discriminating_return() -> Result<(), String> {
    let exact = "assert pad(*args) == expected";
    for (rows, assertion) in [
        ("([[1, 2]], 'pair'), ([[1]], 'other')", exact),
        (
            "((('a', 'b', 'c'),), 'other')",
            "assert expected == pad(*args)",
        ),
    ] {
        let finding = classify_splat_length(SPLAT_LENGTH_OWNER, rows, assertion)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
        assert!(finding.activation.missing_discriminators.is_empty());
    }
    for (source, rows, body) in [
        (SPLAT_LENGTH_OWNER.to_owned(), "([[1]], 'other')", exact),
        (
            SPLAT_LENGTH_OWNER.to_owned(),
            "([[1, 2]], 'neither')",
            exact,
        ),
        (
            SPLAT_LENGTH_OWNER.replace("'other'", "'pair'"),
            "([[1, 2]], 'pair')",
            exact,
        ),
        (
            SPLAT_LENGTH_OWNER.to_owned(),
            "([[1, 2]], 'pair')",
            "pad(*args)\n    assert pad([1]) == 'other'",
        ),
        (
            SPLAT_LENGTH_OWNER.to_owned(),
            "([[1, 2]], 'other')",
            "args[0].clear()\n    assert pad(*args) == expected",
        ),
        (
            format!("{SPLAT_LENGTH_OWNER}    yield 'never reached'\n"),
            "([[1, 2]], 'pair')",
            exact,
        ),
        (
            format!("len = lambda seq: 1\n{SPLAT_LENGTH_OWNER}"),
            "([[1, 2]], 'pair')",
            exact,
        ),
    ] {
        let finding = classify_splat_length(&source, rows, body)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{source}\n{rows}\n{body}"
        );
    }
    let uncertain = classify_splat_length(SPLAT_LENGTH_OWNER, "([range(3)], 'other')", exact)?;
    assert_eq!(
        uncertain.class,
        ExposureClass::StaticUnknown,
        "{uncertain:?}"
    );
    assert_eq!(
        uncertain.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    let named = classify_splat_length_module(
        SPLAT_LENGTH_OWNER,
        "import pytest
from src.subject import pad
ROWS = [([[1, 2]], 'pair')]
@pytest.mark.parametrize('args, expected', ROWS)
def test_pad(args, expected):
    assert pad(*args) == expected
",
    )?;
    assert_eq!(named.class, ExposureClass::Exposed, "{named:?}");
    let mutated_named = classify_splat_length_module(
        SPLAT_LENGTH_OWNER,
        "import pytest
from src.subject import pad
ROWS = [([[1, 2]], 'pair')]
ROWS.append(([[1]], 'other'))
@pytest.mark.parametrize('args, expected', ROWS)
def test_pad(args, expected):
    assert pad(*args) == expected
",
    )?;
    assert_ne!(
        mutated_named.class,
        ExposureClass::Exposed,
        "{mutated_named:?}"
    );
    Ok(())
}

#[test]
fn parametrized_splat_length_checks_the_result_selected_by_each_guard() -> Result<(), String> {
    // A two-element input changes branches but both branches render "a and b".
    // Three elements distinguish the two formats, even with opaque sibling rows.
    let source = "def pad(items):\n    words = [str(x) for x in items]\n    if not words:\n        return ''\n    if len(words) == 1:\n        return words[0]\n    elif len(words) == 3:\n        return f'{words[0]} and {words[1]}'\n    else:\n        return ', '.join(words[:-1]) + f' and {words[-1]}'\n";
    let exact = "assert pad(*args) == expected";
    let same = classify_splat_length(source, "([['a','b']], 'a and b')", exact)?;
    assert_eq!(same.class, ExposureClass::WeaklyExposed, "{same:?}");
    let separated = classify_splat_length(
        source,
        "([range(3)], 'unknown'), ([[1,'b','c']], '1, b and c')",
        exact,
    )?;
    assert_eq!(separated.class, ExposureClass::Exposed, "{separated:?}");
    Ok(())
}

#[test]
fn a_rebinding_in_an_untaken_arm_does_not_hide_predicate_agreement() -> Result<(), String> {
    let source = "def label(n, unit='B'):\n    if unit == 'K':\n        n = n // 1024\n    if n <= 1:\n        return 'one'\n    return f'{n}{unit}'\n";
    let classify = |assertion: &str| {
        classify_edit_case(
            source,
            &format!("from src.subject import label\n\ndef test_label():\n    {assertion}\n"),
            4,
            "    if n == 1:",
            "    if n <= 1:",
        )
    };
    for assertion in ["assert label(5) == '5B'", "assert label(1) == 'one'"] {
        let finding = classify(assertion)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        assert!(
            finding
                .missing
                .iter()
                .any(|entry| entry.contains("same truth value")),
            "{finding:?}"
        );
    }
    let formatted = "def label(\n    n, unit='B',\n):\n    # Convert only kilobytes.\n    if unit == 'K':\n        n = n // 1024\n\n    if n <= 1:\n        return 'one'\n    return f'{n}{unit}'\n";
    let finding = classify_edit_case(
        formatted,
        "from src.subject import label\n\ndef test_label():\n    assert label(5) == '5B'\n",
        8,
        "    if n == 1:",
        "    if n <= 1:",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    for assertion in [
        "assert label(0) == '0B'",
        "assert label(5, 'K') == '0K'",
        "assert label(5) == '5B'\n    assert label(0) == '0B'",
    ] {
        assert_eq!(
            classify(assertion)?.class,
            ExposureClass::Exposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn an_added_comparison_requires_a_row_that_changes_the_condition() -> Result<(), String> {
    let source = "def label(n, unit='B'):\n    if n == 1 and unit != 'K':\n        return 'one'\n    return f'{n}{unit}'\n";
    let classify = |assertion: &str| {
        classify_edit_case(
            source,
            &format!("from src.subject import label\n\ndef test_label():\n    {assertion}\n"),
            2,
            "    if n == 1:",
            "    if n == 1 and unit != 'K':",
        )
    };
    // The added operand is the whole edit, so the advice names it and the
    // input that reaches it (#18855), not only the two unequal conditions.
    let input = "inputs where `unit != 'K'` is false and every other operand is true";
    for (assertion, observed) in [
        (
            "assert label(5) == '5B'",
            "`unit != 'K'` is never evaluated",
        ),
        (
            "assert label(1) == 'one'",
            "the same value before and after the edit",
        ),
    ] {
        let finding = classify(assertion)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        assert!(
            finding
                .missing
                .iter()
                .any(|entry| entry.contains(observed) && entry.contains(input)),
            "{finding:?}"
        );
    }
    // Each row satisfies one conjunct, but neither call separates the versions.
    let mixed = "assert label(5, 'K') == '5K'\n    assert label(1, 'B') == 'one'";
    assert_eq!(classify(mixed)?.class, ExposureClass::WeaklyExposed);
    for assertion in [
        "assert label(1, 'K') == 'one'",
        "assert label(True, 'K') == 'one'",
    ] {
        assert_eq!(classify(assertion)?.class, ExposureClass::Exposed);
    }
    // The explicit input 5 misses the change; the recursive call on (1, 'K')
    // separates the versions.
    let recursive = "def label(n, unit='B'):\n    if n == 1 and unit != 'K':\n        return 'one'\n    if n > 1:\n        return label(1, 'K')\n    return 'other'\n";
    let finding = classify_edit_case(
        recursive,
        "from src.subject import label\n\ndef test_label():\n    assert label(5) == 'one'\n",
        2,
        "    if n == 1:",
        "    if n == 1 and unit != 'K':",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn widening_equality_requires_a_distinguishing_return_assertion() -> Result<(), String> {
    let file = Path::new("src/subject.py");
    let before = "    if n == 1:";
    for (op, input, expected, fallback, class) in [
        ("<=", 0, "0B", "f'{n}{unit}'", ExposureClass::Exposed),
        ("<=", 1, "one", "f'{n}{unit}'", ExposureClass::WeaklyExposed),
        ("<=", 2, "2B", "f'{n}{unit}'", ExposureClass::WeaklyExposed),
        (">=", 0, "0B", "f'{n}{unit}'", ExposureClass::WeaklyExposed),
        (">=", 1, "one", "f'{n}{unit}'", ExposureClass::WeaklyExposed),
        (">=", 2, "2B", "f'{n}{unit}'", ExposureClass::Exposed),
        ("<=", 0, "one", "'one'", ExposureClass::WeaklyExposed),
        ("<=", 0, "neither", "'other'", ExposureClass::WeaklyExposed),
    ] {
        let after = format!("    if n {op} 1:");
        let source = format!(
            "def label(n, unit='B'):\n{after}\n        return 'one'\n    return {fallback}\n"
        );
        let tests = format!(
            "from src.subject import label\n\ndef test_label():\n    assert label({input}) == '{expected}'\n"
        );
        let finding = super::classify_change_with_context(
            file,
            2,
            &after,
            Some(before),
            &extract_owners(file, &source),
            &extract_tests(Path::new("tests/test_subject.py"), &tests),
            super::PythonNoBehaviorContext {
                sole_line_replacement: true,
                ..Default::default()
            },
            Some(&source),
        )
        .ok_or("missing predicate finding")?;
        assert_eq!(finding.class, class, "{op} {input} {expected}: {finding:?}");
        assert!(
            !finding
                .evidence
                .iter()
                .any(|s| s == "missing_discriminator: n == 1"),
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_widened_equality_checks_the_other_assertions_and_the_missing_input() -> Result<(), String> {
    let file = Path::new("src/subject.py");
    for (bound, fallback, assertions, expected) in [
        (
            "1",
            "'different'",
            "assert label(0) == 'different'\n    assert label(1) == 'same'",
            ExposureClass::Exposed,
        ),
        (
            "1",
            "'different'",
            "assert label(1) == 'same'\n    assert label(0) == 'different'",
            ExposureClass::Exposed,
        ),
        (
            "1",
            "'different'",
            "assert label(1) == 'never'\n    assert label(0) == 'different'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "1",
            "'different'",
            "assert label(0) == 'different'\n    assert label(1) == 'never'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "1",
            "'same'",
            "assert label(1) == 'same'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "n",
            "'different'",
            "assert label(1) == 'same'",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let old = format!("    if n == {bound}:");
        let new = format!("    if n <= {bound}:");
        let src = format!("def label(n):\n{new}\n        return 'same'\n    return {fallback}\n");
        let test_src =
            format!("from src.subject import label\n\ndef test_label():\n    {assertions}\n");
        let finding = super::classify_change_with_context(
            file,
            2,
            &new,
            Some(&old),
            &extract_owners(file, &src),
            &extract_tests(Path::new("tests/test_subject.py"), &test_src),
            super::PythonNoBehaviorContext {
                sole_line_replacement: true,
                ..Default::default()
            },
            Some(&src),
        )
        .ok_or("expected a predicate finding")?;
        assert_eq!(finding.class, expected, "{bound} {assertions}: {finding:?}");
        if fallback == "'same'" || bound == "n" {
            assert!(
                !finding
                    .evidence
                    .iter()
                    .any(|s| s.starts_with("missing_discriminator: n < ")),
                "{finding:?}"
            );
        }
    }
    Ok(())
}

// #18345: the related-row reorder keys on the attributes a changed line reads
// through `self.` / `cls.`, with and without leading underscores, and never on
// a longer receiver (`myself.`), a chained attribute (`a.self.`, the inner
// receiver of `self.self.`) or a method call (`self._clamp(`).
#[test]
fn self_attribute_names_reads_self_and_cls_attributes_only() {
    assert_eq!(
        super::self_attribute_names("if table_width > self._max_table_width:"),
        vec![
            "_max_table_width".to_string(),
            "max_table_width".to_string()
        ]
    );
    assert_eq!(
        super::self_attribute_names("return cls.limit + myself.other + a.self.x"),
        vec!["limit".to_string()]
    );
    assert!(super::self_attribute_names("if value > limit:").is_empty());
    assert_eq!(
        super::self_attribute_names("if self.self.depth > self._clamp(x):"),
        vec!["self".to_string()]
    );
}

// #18375 review: a plain, annotated or tuple assignment target is a store,
// not a read; an augmented target reads first; a subscript or deeper
// attribute target reads the attribute it indexes.
#[test]
fn self_attribute_names_skips_store_targets_and_keeps_reads() {
    let names = |line: &str| super::self_attribute_names(line);
    assert_eq!(
        names("        self.output = self.limit"),
        vec!["limit".to_string()]
    );
    assert_eq!(
        names("self.output: int = self.limit"),
        vec!["limit".to_string()]
    );
    assert_eq!(names("self.a, self.b = self.c, 1"), vec!["c".to_string()]);
    assert_eq!(names("self.a = self.b = self.c"), vec!["c".to_string()]);
    assert!(names("        self.output = value").is_empty());
    assert!(names("    self.output: int").is_empty());
    assert_eq!(
        names("self.count += self.step"),
        vec!["count".to_string(), "step".to_string()]
    );
    assert_eq!(
        names("self.items[self.key] = value"),
        vec!["items".to_string(), "key".to_string()]
    );
    assert_eq!(names("self.inner.depth = 1"), vec!["inner".to_string()]);
    assert_eq!(
        names("return self.a == self.b"),
        vec!["a".to_string(), "b".to_string()]
    );
    assert_eq!(names("if self.ready: x = 1"), vec!["ready".to_string()]);
    assert_eq!(
        names("result = call(limit=self.limit)"),
        vec!["limit".to_string()]
    );
    assert_eq!(names("x = '=' if self.on else 0"), vec!["on".to_string()]);
}

#[test]
fn self_attribute_names_reads_attributes_on_continuation_lines() {
    let names = |line: &str| super::self_attribute_names(line);
    // Keyword arguments on a continuation line of a call are not targets.
    assert_eq!(
        names("    width=self.width, indent=self.indent,"),
        vec!["width".to_string(), "indent".to_string()]
    );
    assert_eq!(names("    self.b, key=1,"), vec!["b".to_string()]);
    assert_eq!(names("    self.b, key=1)"), vec!["b".to_string()]);
    assert_eq!(
        names("    self.k: self.v,  # entry"),
        vec!["k".to_string(), "v".to_string()]
    );
    assert_eq!(names("return self.a, lambda v=1: v"), vec!["a".to_string()]);
    // Controls: a whole assignment statement still stores its targets.
    assert_eq!(names("self.a, self.b = self.c, 1"), vec!["c".to_string()]);
    assert_eq!(
        names("self.out = call(self.limit,"),
        vec!["limit".to_string()]
    );
    assert_eq!(
        names("self.out = call(self.limit)  # note,"),
        vec!["limit".to_string()]
    );
}

// #18946 review: a comment or a plain string literal names no attribute read
// (an f-string replacement field does), and a parenthesized or bracketed
// unpacking target stores its attributes.
#[test]
fn self_attribute_names_ignores_comments_and_plain_strings() {
    let names = |line: &str| super::self_attribute_names(line);
    assert_eq!(
        names("if value >= self.limit:  # independent of self.label"),
        vec!["limit".to_string()]
    );
    assert_eq!(
        names("x = 'self.label' if self.on else \"cls.other\""),
        vec!["on".to_string()]
    );
    // Control: an f-string replacement field reads its attribute.
    assert_eq!(
        names("text = f\"{self.limit} of {self.label}\""),
        vec!["limit".to_string(), "label".to_string()]
    );
}

#[test]
fn self_attribute_names_skips_bracketed_unpacking_stores() {
    let names = |line: &str| super::self_attribute_names(line);
    assert_eq!(
        names("(self.output, self.status) = self.limit, 1"),
        vec!["limit".to_string()]
    );
    assert_eq!(
        names("[self.output, self.status] = self.limit, 1"),
        vec!["limit".to_string()]
    );
    // Controls: a subscript inside the group and a right-hand tuple read.
    assert_eq!(
        names("(self.items[self.key], self.status) = value, 1"),
        vec!["items".to_string(), "key".to_string()]
    );
    assert_eq!(
        names("result = (self.a, self.b)"),
        vec!["a".to_string(), "b".to_string()]
    );
}

#[test]
fn text_names_identifier_matches_whole_identifiers_only() {
    assert!(super::text_names_identifier(
        "t.max_table_width = 5",
        "max_table_width"
    ));
    assert!(!super::text_names_identifier(
        "t.max_table_widths = 5",
        "max_table_width"
    ));
    assert!(!super::text_names_identifier(
        "t._max_table_width_x",
        "max_table_width"
    ));
    assert!(!super::text_names_identifier("no match here", "limit"));
}

// #17580: an assertion expecting only builtin classes the changed raise is
// not an instance of never catches it, whatever its pattern or joined
// comparison (python-semver `Version.parse`: `pytest.raises(IndexError,
// match=...)` and `pytest.raises(TypeError) as e` beside the sibling
// `match="maximum length"`).
#[test]
fn other_class_assertion_does_not_credit_a_message_edit() -> Result<(), String> {
    let head = "import pytest\nfrom src.subject import check\n\ndef test_value():\n    assert check(1) == 1\n";
    let index = "\ndef test_index():\n    with pytest.raises(IndexError, match=\"part undefined\"):\n        check(int(\"10\"))\n";
    let type_compare = "\ndef test_type():\n    with pytest.raises(TypeError) as error:\n        check(None)\n    assert str(error.value) == \"negative value: must be at least zero\"\n";
    let tuple = "\ndef test_tuple():\n    with pytest.raises((IndexError, TypeError), match=\"negative value: must be at least\"):\n        check(int(\"-1\"))\n";
    let sibling = "\ndef test_large():\n    with pytest.raises(ValueError, match=\"too large\"):\n        check(int(\"10\"))\n";
    for (shape, tests, needle) in [
        (
            "index only",
            format!("{head}{index}"),
            "another exception class (`IndexError`)",
        ),
        (
            "type with a comparison",
            format!("{head}{type_compare}"),
            "`TypeError`",
        ),
        ("tuple", format!("{head}{tuple}"), "`IndexError, TypeError`"),
        (
            "beside a sibling pattern",
            format!("{head}{index}{type_compare}{sibling}"),
            "other strong related error assertions expect only another exception class (`IndexError`, `TypeError`)",
        ),
    ] {
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        let reason = missing_boundary(&finding, "message \"negative value: must be at most zero\"")
            .ok_or_else(|| format!("{shape}: missing discriminator absent: {finding:?}"))?;
        assert!(reason.contains(needle), "{shape}: {reason}");
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{shape}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn class_that_may_catch_the_raise_keeps_its_credit() -> Result<(), String> {
    // `Exception` and a custom class may catch a `ValueError`; a test module
    // that binds `IndexError` to `ValueError` makes it the raised class; an
    // assertion that names the raised class itself is read by its pattern.
    // Each one tells the old message apart, so the credit stays.
    let head = "import pytest\nfrom src.subject import check\n\ndef test_value():\n    assert check(1) == 1\n";
    let rebound = "import pytest\nfrom src.subject import check\n\nIndexError = ValueError\n\ndef test_value():\n    assert check(1) == 1\n";
    let compare = |class: &str| {
        format!(
            "\ndef test_message():\n    with pytest.raises({class}) as error:\n        check(int(\"-1\"))\n    assert str(error.value) == \"negative value: must be at least zero\"\n"
        )
    };
    let imported = "import pytest\nfrom src.subject import check\nfrom src.errors import IndexError\n\ndef test_value():\n    assert check(1) == 1\n";
    for (shape, tests) in [
        ("Exception", format!("{head}{}", compare("Exception"))),
        ("custom class", format!("{head}{}", compare("BadInput"))),
        (
            "rebound name",
            format!("{rebound}{}", compare("IndexError")),
        ),
        (
            "imported name",
            format!("{imported}{}", compare("IndexError")),
        ),
        ("raised class", format!("{head}{}", compare("ValueError"))),
    ] {
        let finding = classify_message_change(SIBLING_SOURCE, &tests)?;
        assert!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_none(),
            "{shape}: {finding:?}"
        );
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{shape}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn two_step_message_reads_the_wrapping_block_around_its_raise() -> Result<(), String> {
    // #17580 review: in the two-step `msg = "..."` form the changed line is
    // the assignment, so the enclosing-block check reads the resolved
    // `raise ValueError(msg)`. A `try` around that raise (not the assignment)
    // can re-raise the message wrapped, and a pattern on the wrapped text
    // tells the edit apart; without the `try` the matches-neither pattern pins
    // the sibling raise.
    let wrapped = "def check(x):\n    if x > 9:\n        raise ValueError(\"too large\")\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        try:\n            raise ValueError(msg)\n        except ValueError as error:\n            raise ValueError(f\"check: {error}\")\n    return x\n";
    let plain = "def check(x):\n    if x > 9:\n        raise ValueError(\"too large\")\n    if x < 0:\n        msg = \"negative value: must be at most zero\"\n        raise ValueError(msg)\n    return x\n";
    for (shape, source, pattern, class) in [
        (
            "try around the raise",
            wrapped,
            "check. negative value. must be at least",
            ExposureClass::Exposed,
        ),
        ("no try", plain, "too large", ExposureClass::WeaklyExposed),
    ] {
        let file = Path::new("src/subject.py");
        let owners = extract_owners(file, source);
        let tests_text = sibling_tests("ValueError", &[(pattern, -1)]);
        let tests = extract_tests(Path::new("tests/test_subject.py"), &tests_text);
        let finding = classify_change_with_source(
            file,
            5,
            LOCAL_NEW_LINE,
            Some(LOCAL_OLD_LINE),
            &owners,
            &tests,
            Some(source),
        )
        .ok_or_else(|| format!("{shape}: message change must produce a finding"))?;
        assert_eq!(
            missing_boundary(&finding, "message \"negative value: must be at most zero\"")
                .is_some(),
            class == ExposureClass::WeaklyExposed,
            "{shape}: {finding:?}"
        );
        assert_eq!(finding.class, class, "{shape}: {finding:?}");
    }
    Ok(())
}

// #18100 J2, adapted from CTFd's country-code validator. The two accepted
// country codes fall through to None on both versions; the empty code raises
// on the new side and the newly accepted code raises on the old side.
#[test]
fn direct_none_identity_uses_the_actual_return_or_raise() -> Result<(), String> {
    let source = "def validate(code):\n    if code == 'x':\n        return\n    if code not in ('US', 'DE'):\n        raise ValueError('invalid')\n";
    for (pin, strength, expected) in [
        (
            "assert validate('') is None",
            OracleStrength::Strong,
            ExposureClass::Exposed,
        ),
        (
            "assert None is validate('x'), 'expected a normal return'",
            OracleStrength::Strong,
            ExposureClass::Exposed,
        ),
        (
            "assert validate('US') is None",
            OracleStrength::Strong,
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert validate('US') is not None",
            OracleStrength::Weak,
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = none_identity_case(source, 2, "    if code == '':", pin)?;
        assert_eq!(finding.class, expected, "{pin}: {finding:?}");
        assert_eq!(finding.related_tests[0].oracle_strength, strength, "{pin}");
    }
    for pin in [
        r#"assert validate("\x78") is None"#,
        "assert validate('' 'x') is None",
        "assert validate('') is None  # normal return",
        "note = 'préface'; assert validate('') is None",
        "assert (\n        validate('')\n        is None\n    )",
        "assert validate(\n        ''\n    ) is None",
    ] {
        let defaulted = source.replace("def validate(code):", "def validate(code='US'):");
        let finding = none_identity_case(&defaulted, 2, "    if code == '':", pin)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{pin}: {finding:?}");
    }
    for pin in [
        "try:\n        assert validate('') is None\n    except ValueError:\n        pass",
        "with silence(ValueError):\n        assert validate('') is None",
        "if True:\n        return\n    assert validate('') is None",
        "for _ in (1,):\n        return\n    assert validate('') is None",
    ] {
        let finding = none_identity_case(source, 2, "    if code == '':", pin)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{pin}: {finding:?}");
    }
    let same = none_identity_case(
        source,
        2,
        "    if code == '':",
        "assert validate('US') is None",
    )?;
    assert!(
        same.missing.iter().any(|reason| {
            reason.contains("same assertion result")
                && reason.contains("assert validate('') is None")
                && reason.contains("passes before the edit")
        }),
        "{}",
        same.missing.join("\n")
    );
    let wider = "def validate(code):\n    if code in ('US', 'DE'):\n        return None\n    raise ValueError('invalid')\n";
    let now_accepted = none_identity_case(
        wider,
        2,
        "    if code in ('US',):",
        "assert validate('US') is None",
    )?;
    assert!(
        now_accepted.missing.iter().any(|reason| {
            reason.contains("assert validate('DE') is None")
                && reason.contains("passes after the edit")
        }),
        "{}",
        now_accepted.missing.join("\n")
    );
    let equivalent =
        "def validate(code):\n    if code == 'x':\n        return None\n    return None\n";
    let unchanged = none_identity_case(
        equivalent,
        2,
        "    if code == '':",
        "assert validate('US') is None",
    )?;
    assert!(
        unchanged
            .missing
            .iter()
            .any(|reason| reason.ends_with("same assertion result on both versions.")),
        "{}",
        unchanged.missing.join("\n")
    );
    // CTFd's full validator uses an imported lookup after the first guard.
    // The direct return pin already exists even when that path is unreadable.
    let opaque = "from countries import lookup\n\ndef validate(code):\n    if code.strip() == 'x':\n        return\n    if lookup(code) is None:\n        raise ValueError('invalid')\n";
    let finding = none_identity_case(
        opaque,
        4,
        "    if code.strip() == '':",
        "assert validate('') is None",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("suggested_test_file: ")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn direct_none_identity_never_confuses_a_side_effect_with_the_return() -> Result<(), String> {
    for (source, line, old, pin, expected) in [
        (
            "def validate(code):\n    return 1\n",
            2,
            "    return None",
            "assert validate('') is None",
            ExposureClass::Exposed,
        ),
        (
            "def validate(code):\n    return 2\n",
            2,
            "    return 1",
            "assert validate('') is None",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def validate(code):\n    print('b')\n",
            2,
            "    print('a')",
            "assert validate('') is None",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def validate(code):\n    if code == 'x':\n        return None\n    return None\n",
            2,
            "    if code == '':",
            "assert validate('') is None",
            ExposureClass::WeaklyExposed,
        ),
        (
            "def validate(code):\n    return 1\n",
            2,
            "    return None",
            "assert other(validate('')) is None",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = none_identity_case(source, line, old, pin)?;
        assert_eq!(finding.class, expected, "{source}\n{pin}: {finding:?}");
    }
    Ok(())
}

// #18100 J2 review: a guard edit that makes the call raise a runner skip
// turns the exact None pin into a skipped test, not a failing one, so the
// raise is not an observed difference. Only an ordinary builtin failure,
// raised with literal arguments and no cause, from a module that does not
// rebind the name, counts as the call not returning None.
#[test]
fn direct_none_identity_does_not_read_a_skip_raise_as_a_failure() -> Result<(), String> {
    let shaped = |raise: &str| {
        format!(
            "import unittest\nimport pytest\n\nclass Unavailable(unittest.SkipTest):\n    pass\n\ndef validate(region):\n    if region == 'US':\n        {raise}\n    return None\n"
        )
    };
    let positive = shaped("raise ValueError('region unavailable')");
    let finding = none_identity_case(
        &positive,
        8,
        "    if region == 'CA':",
        "assert validate('US') is None",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "control: {finding:?}"
    );
    for raise in [
        "raise unittest.SkipTest('region unavailable')",
        "raise Unavailable('region unavailable')",
        "raise pytest.skip.Exception('region unavailable')",
        "raise",
        "raise ValueError(str(region))",
        "raise ValueError('x') from Unavailable()",
        "raise SystemExit(0)",
    ] {
        let finding = none_identity_case(
            &shaped(raise),
            8,
            "    if region == 'CA':",
            "assert validate('US') is None",
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{raise}: {finding:?}"
        );
    }
    let rebound = positive.replacen(
        "import pytest\n",
        "import pytest\nValueError = unittest.SkipTest\n",
        1,
    );
    let finding = none_identity_case(
        &rebound,
        9,
        "    if region == 'CA':",
        "assert validate('US') is None",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "rebound ValueError: {finding:?}"
    );
    Ok(())
}

fn none_identity_case(source: &str, line: usize, old: &str, pin: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let tests = format!(
        "from src.subject import validate\n\ndef other(*args):\n    return None\n\ndef test_validate():\n    {pin}\n"
    );
    let tests = extract_tests(Path::new("tests/test_subject.py"), &tests);
    assert_eq!(tests.len(), 1);
    super::classify_change_with_context(
        file,
        line,
        source.lines().nth(line - 1).ok_or("missing changed line")?,
        Some(old),
        &extract_owners(file, source),
        &tests,
        super::PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(source),
    )
    .ok_or_else(|| "expected a finding for the validator".to_owned())
}
