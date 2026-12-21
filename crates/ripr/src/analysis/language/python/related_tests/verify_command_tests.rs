#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::PythonFramework;
use super::super::bool_oracle::mark_repair_blocked_by_class_rewrite;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{
    PythonRelatedCandidate, PythonRelationKind, python_repair_placement,
    python_repair_placement_on, verify_command_for_test_on,
};
use crate::domain::{ExposureClass, ProbeFamily};
use std::path::Path;

const UNITTEST: &str = "import unittest\nclass CheckoutTests(unittest.TestCase):\n    def test_same(self):\n        self.assertTrue(checkout())\n";

#[test]
fn unittest_literal_path_dots_cannot_name_another_module() {
    // Each literal path has the same old dotted spelling as a different
    // directory/module layout. The extension's separator is the only dot
    // that can be removed without changing filesystem identity.
    for path in [
        "tests/test_checkout.v2.py",
        "tests.v2/test_checkout.py",
        "tests/test_checkout.py.py",
        "tests.v2\\test_checkout.py",
    ] {
        let tests = extract_tests(Path::new(path), UNITTEST);
        assert_eq!(tests.len(), 1, "{path}");
        let test = &tests[0];
        assert_eq!(test.framework, PythonFramework::Unittest);
        assert_eq!(test.qualified_name, "CheckoutTests.test_same");
        assert_eq!(verify_command_for_test_on(test, false), None, "{path}");
        assert_eq!(
            python_repair_placement_on(
                &ExposureClass::WeaklyExposed,
                &[PythonRelatedCandidate {
                    test,
                    relation: PythonRelationKind::SyntacticCall,
                    forwarder: None,
                }],
                None,
                false,
            ),
            None,
            "a refused selector cannot become a high-confidence repair: {path}"
        );
    }
}

#[test]
fn unittest_dot_free_paths_preserve_qualified_and_quoted_selectors() {
    for (path, command) in [
        (
            "tests/test_checkout.py",
            "python -m unittest tests.test_checkout.CheckoutTests.test_same",
        ),
        (
            "./tests/test_checkout.py",
            "python -m unittest tests.test_checkout.CheckoutTests.test_same",
        ),
        (
            "tests\\test_checkout.py",
            "python -m unittest tests.test_checkout.CheckoutTests.test_same",
        ),
        (
            "tests/my file.py",
            "python -m unittest 'tests.my file'.CheckoutTests.test_same",
        ),
        (
            "tests/o'brien.py",
            "python -m unittest 'tests.o'\\''brien'.CheckoutTests.test_same",
        ),
        (
            "tests/foo$(id).py",
            "python -m unittest 'tests.foo$(id)'.CheckoutTests.test_same",
        ),
    ] {
        let tests = extract_tests(Path::new(path), UNITTEST);
        assert_eq!(tests.len(), 1, "{path}");
        assert_eq!(
            verify_command_for_test_on(&tests[0], false).as_deref(),
            Some(command)
        );
    }
}

/// #8752: on Windows hosts the suggested command must use the cmd /
/// PowerShell double-quote grammar, and the node id must sit inside the
/// quotes — cmd only strips surrounding quotes when an argument both starts
/// and ends with one, so `pytest "path"::test` would pass the quote bytes to
/// pytest. Plain paths stay bare on every grammar.
#[test]
fn verify_command_quotes_for_the_windows_host_grammar() {
    let pytest_source = "def test_ok():\n    assert True\n";
    let spaced = extract_tests(Path::new("tests/my file.py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&spaced[0], true).as_deref(),
        Some(r#"python -m pytest "tests/my file.py::test_ok""#)
    );
    let apostrophe = extract_tests(Path::new("tests/o'brien.py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&apostrophe[0], true).as_deref(),
        Some(r#"python -m pytest "tests/o'brien.py::test_ok""#)
    );
    // An embedded double quote is doubled per the PowerShell grammar.
    let embedded_quote = extract_tests(Path::new("tests/we\"ird.py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&embedded_quote[0], true).as_deref(),
        Some(r#"python -m pytest "tests/we""ird.py::test_ok""#)
    );
    // Separators normalize to `/` before quoting, so a backslash path is
    // bare forward-slash spelling on Windows.
    let backslash = extract_tests(Path::new("tests\\sub\\test_ok.py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&backslash[0], true).as_deref(),
        Some("python -m pytest tests/sub/test_ok.py::test_ok")
    );
    // The unittest selector is quoted whole so cmd strips the quotes.
    let unittest_spaced = extract_tests(Path::new("tests/my file.py"), UNITTEST);
    assert_eq!(
        verify_command_for_test_on(&unittest_spaced[0], true).as_deref(),
        Some(r#"python -m unittest "tests.my file.CheckoutTests.test_same""#)
    );
    // A plain selector stays byte-identical to the POSIX rendering.
    let plain = extract_tests(Path::new("tests/test_checkout.py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&plain[0], true).as_deref(),
        Some("python -m pytest tests/test_checkout.py::test_ok")
    );
    // Bytes that cmd or PowerShell expand inside double quotes get no
    // paste-ready command on Windows; the POSIX grammar still quotes them.
    for path in ["tests/foo$(id).py", "tests/100%.py", "tests/a`b.py"] {
        let tests = extract_tests(Path::new(path), pytest_source);
        assert_eq!(tests.len(), 1, "{path}");
        assert_eq!(
            verify_command_for_test_on(&tests[0], true),
            None,
            "expandable bytes must not become a paste-ready command: {path}"
        );
    }
    let expandable = extract_tests(Path::new("tests/foo$(id).py"), pytest_source);
    assert_eq!(
        verify_command_for_test_on(&expandable[0], false).as_deref(),
        Some("python -m pytest 'tests/foo$(id).py'::test_ok"),
        "POSIX single quotes still neutralize the metacharacters"
    );
}

#[test]
fn repair_placement_uses_first_runnable_oracle_relation() -> Result<(), String> {
    let dotted = extract_tests(Path::new("tests/test_checkout.v2.py"), UNITTEST);
    let plain = extract_tests(Path::new("tests/test_plain.py"), UNITTEST);
    let later = extract_tests(Path::new("tests/test_later.py"), UNITTEST);
    let candidates = [
        PythonRelatedCandidate {
            test: &dotted[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &later[0],
            relation: PythonRelationKind::SameStem,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &plain[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &later[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
    ];
    let placement =
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates, None, false)
            .ok_or("later runnable oracle relation must retain a repair route")?;
    assert_eq!(placement.suggested_test_file, "tests/test_plain.py");
    assert_eq!(placement.suggested_test_name, "test_same");
    assert_eq!(placement.suggested_test_line, None);
    assert_eq!(
        placement.verify_command,
        "python -m unittest tests.test_plain.CheckoutTests.test_same"
    );
    assert_eq!(
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates[..2], None, false),
        None,
        "an advisory relation cannot replace a refused oracle relation"
    );
    Ok(())
}

#[test]
fn repair_placement_quotes_the_verify_command_for_windows_hosts() -> Result<(), String> {
    // #8752: the stored node id keeps the raw spelling while the verify
    // command uses the host grammar, so a Windows consumer can paste it.
    let tests = extract_tests(
        Path::new("tests/my file.py"),
        "def test_same():\n    assert checkout()\n",
    );
    assert_eq!(tests.len(), 1);
    let candidates = [PythonRelatedCandidate {
        test: &tests[0],
        relation: PythonRelationKind::SyntacticCall,
        forwarder: None,
    }];
    let placement =
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates, None, true)
            .ok_or("spaced pytest relation must retain a repair route")?;
    assert_eq!(placement.suggested_test_file, "tests/my file.py");
    assert_eq!(
        placement.suggested_test_node_id.as_deref(),
        Some("tests/my file.py::test_same")
    );
    assert_eq!(
        placement.verify_command,
        r#"python -m pytest "tests/my file.py::test_same""#
    );
    Ok(())
}

#[test]
fn repair_placement_withholds_windows_expandable_paths() {
    // #8752: a path whose bytes cmd or PowerShell expand inside double
    // quotes cannot become a paste-ready repair route; the placement is
    // withheld like the dotted-path refusal, not emitted as a broken command.
    let tests = extract_tests(
        Path::new("tests/foo$(id).py"),
        "def test_same():\n    assert checkout()\n",
    );
    assert_eq!(tests.len(), 1);
    let candidates = [PythonRelatedCandidate {
        test: &tests[0],
        relation: PythonRelationKind::SyntacticCall,
        forwarder: None,
    }];
    assert_eq!(
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates, None, true),
        None,
        "an expandable path must not become a paste-ready command"
    );
    assert!(
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates, None, false)
            .is_some(),
        "the POSIX grammar keeps the verify route"
    );
}

#[test]
fn repair_placement_distinguishes_same_file_method_names() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/test_mixed.v2.py"),
        "import unittest\nfrom checkout import checkout\nclass Bad(unittest.TestCase):\n    def test_same(self):\n        self.assertTrue(checkout())\nclass TestGood:\n    def test_same(self):\n        checkout()\n",
    );
    assert_eq!(tests.len(), 2);
    let candidates: Vec<_> = tests
        .iter()
        .map(|test| PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        })
        .collect();
    let placement =
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &candidates, None, false)
            .ok_or("pytest fallback must keep its source identity")?;
    assert_eq!(placement.suggested_test_file, "tests/test_mixed.v2.py");
    assert_eq!(placement.suggested_test_name, "test_same");
    assert_eq!(placement.suggested_test_line, Some(7));
    assert_eq!(
        placement.verify_command,
        "python -m pytest tests/test_mixed.v2.py::TestGood::test_same"
    );
    Ok(())
}

#[test]
fn pytest_keeps_literal_path_dots_in_its_file_selector() {
    for (path, command) in [
        (
            "tests/test_checkout.v2.py",
            "python -m pytest tests/test_checkout.v2.py::test_same",
        ),
        (
            "tests.v2/test_checkout.py",
            "python -m pytest tests.v2/test_checkout.py::test_same",
        ),
    ] {
        let tests = extract_tests(Path::new(path), "def test_same():\n    assert checkout()\n");
        assert_eq!(tests.len(), 1, "{path}");
        assert_eq!(tests[0].framework, PythonFramework::Pytest);
        assert_eq!(
            verify_command_for_test_on(&tests[0], false).as_deref(),
            Some(command)
        );
    }
}

const LOADER_TESTS: &str = "import unittest\nclass LoadTests(unittest.TestCase):\n    def test_load(self):\n        self.assertEqual(load(b\"x\"), \"x\")\n\n    def test_incorrect_load(self):\n        with self.assertRaises(TypeError):\n            load(\"x\")\n";

const SIBLING_TESTS: &str = "import unittest\nclass OneTests(unittest.TestCase):\n    def test_too_long_message(self):\n        self.assertRaisesRegex(ValueError, \"got more\", lambda: load(\"long\"))\n\n    def test_too_short(self):\n        self.assertRaises(ValueError, lambda: load(\"\"))\n";

#[test]
fn error_path_repair_targets_the_test_that_asserts_an_exception() -> Result<(), String> {
    // #17436: a changed raise message weakly exposed by an exception
    // assertion must not be routed to a happy-path test whose return-value
    // assertion sorts first. Other families keep the first runnable relation.
    let tests = extract_tests(Path::new("tests/test_loader.py"), LOADER_TESTS);
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0].name, "test_load");
    assert_eq!(tests[1].name, "test_incorrect_load");
    let candidates = [
        PythonRelatedCandidate {
            test: &tests[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &tests[1],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
    ];
    let error = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &candidates,
        &ProbeFamily::ErrorPath,
        None,
    )
    .ok_or("error-path repair must keep a route")?;
    assert_eq!(error.suggested_test_name, "test_incorrect_load");
    let value = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &candidates,
        &ProbeFamily::ReturnValue,
        None,
    )
    .ok_or("return-value repair must keep a route")?;
    assert_eq!(value.suggested_test_name, "test_load");
    // With no exception-asserting relation the first runnable one stays.
    let lone = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &candidates[..1],
        &ProbeFamily::ErrorPath,
        None,
    )
    .ok_or("error-path repair without an exception test keeps the first route")?;
    assert_eq!(lone.suggested_test_name, "test_load");
    // A strong pin that did not credit the change observes a sibling raise;
    // the broad exception test is strengthened first, wherever it sorts.
    let sibling = extract_tests(Path::new("tests/test_sibling.py"), SIBLING_TESTS);
    assert_eq!(sibling.len(), 2);
    let ordered = [
        PythonRelatedCandidate {
            test: &tests[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &sibling[0],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
        PythonRelatedCandidate {
            test: &sibling[1],
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        },
    ];
    let broad_first = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &ordered,
        &ProbeFamily::ErrorPath,
        None,
    )
    .ok_or("error-path repair must keep a route")?;
    assert_eq!(broad_first.suggested_test_name, "test_too_short");
    let pinned_only = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &ordered[..2],
        &ProbeFamily::ErrorPath,
        None,
    )
    .ok_or("a pinned exception test is still preferred over a happy path")?;
    assert_eq!(pinned_only.suggested_test_name, "test_too_long_message");
    Ok(())
}

const OTHER_CLASS_TESTS: &str = "import pytest\n\ndef test_rejects_an_end_past_the_region():\n    with pytest.raises(IndexError):\n        clip(\"abc\", 99)\n\ndef test_rejects_cursor_left():\n    with pytest.raises(ValueError):\n        clip(\"<abc\", 1)\n";

fn first_placement(source: &str, raised: &[String]) -> Result<Option<String>, String> {
    let tests = extract_tests(Path::new("tests/test_clip.py"), source);
    if tests.is_empty() {
        return Err(format!("expected tests in {source}"));
    }
    let candidates: Vec<_> = tests
        .iter()
        .map(|test| PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        })
        .collect();
    Ok(python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &candidates,
        &ProbeFamily::ErrorPath,
        Some(raised),
    )
    .map(|placement| placement.suggested_test_name))
}

#[test]
fn error_path_repair_skips_a_test_whose_expected_class_cannot_catch_the_raise() -> Result<(), String>
{
    // #19813: a changed `raise ValueError(...)` cannot be observed under
    // `pytest.raises(IndexError)`, even though that test sorts first.
    let value_error: Vec<String> = ["ValueError", "Exception", "BaseException"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        first_placement(OTHER_CLASS_TESTS, &value_error)?,
        Some("test_rejects_cursor_left".to_string())
    );
    // An `IndexError` raise reads the other way round.
    let index_error: Vec<String> = ["IndexError", "LookupError", "Exception", "BaseException"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        first_placement(OTHER_CLASS_TESTS, &index_error)?,
        Some("test_rejects_an_end_past_the_region".to_string())
    );
    // A base class or a tuple that holds one catches the raise.
    for expected in ["LookupError", "(IndexError, KeyError)", "Exception"] {
        let source = OTHER_CLASS_TESTS
            .replacen("ValueError", "KeyError", 1)
            .replacen(
                "pytest.raises(IndexError)",
                &format!("pytest.raises({expected})"),
                1,
            );
        let raised: Vec<String> = ["KeyError", "LookupError", "Exception", "BaseException"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            first_placement(&source, &raised)?,
            Some("test_rejects_an_end_past_the_region".to_string()),
            "{expected}"
        );
    }
    Ok(())
}

#[test]
fn error_path_repair_has_no_placement_when_no_exception_test_can_catch() -> Result<(), String> {
    // #19813: every exception assertion expects a class outside the raise's
    // chain, so no existing test can be strengthened to observe it.
    let only_index = "import pytest\n\ndef test_keeps_a_prefix():\n    assert clip(\"abc\", 1) == \"a\"\n\ndef test_rejects_an_end_past_the_region():\n    with pytest.raises(IndexError):\n        clip(\"abc\", 99)\n";
    let value_error: Vec<String> = ["ValueError", "Exception", "BaseException"]
        .map(String::from)
        .to_vec();
    assert_eq!(first_placement(only_index, &value_error)?, None);
    // Without a known raised class the exception test is still chosen.
    let tests = extract_tests(Path::new("tests/test_clip.py"), only_index);
    let candidates: Vec<_> = tests
        .iter()
        .map(|test| PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        })
        .collect();
    let unknown = python_repair_placement(
        &ExposureClass::WeaklyExposed,
        None,
        &candidates,
        &ProbeFamily::ErrorPath,
        None,
    )
    .ok_or("an unknown raised class keeps the exception test")?;
    assert_eq!(
        unknown.suggested_test_name,
        "test_rejects_an_end_past_the_region"
    );
    // With no exception assertion at all the first runnable test stays.
    let happy = "def test_keeps_a_prefix():\n    assert clip(\"abc\", 1) == \"a\"\n";
    assert_eq!(
        first_placement(happy, &value_error)?,
        Some("test_keeps_a_prefix".to_string())
    );
    Ok(())
}

const TARGET_OWNER: &str = "class Target:\n    def is_dir(self) -> bool:\n        return True\n";

fn target_placement(owner_source: &str, test_source: &str) -> Result<Option<String>, String> {
    let mut owners = extract_owners(Path::new("src/target.py"), owner_source);
    let owner = owners
        .iter_mut()
        .find(|owner| owner.qualified_name == "Target.is_dir")
        .ok_or("expected the Target.is_dir owner")?;
    let tests = extract_tests(Path::new("tests/test_target.py"), test_source);
    if tests.is_empty() {
        return Err("expected tests".into());
    }
    let candidates: Vec<_> = tests
        .iter()
        .map(|test| PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        })
        .collect();
    Ok(python_repair_placement(
        &ExposureClass::WeaklyExposed,
        Some(owner),
        &candidates,
        &ProbeFamily::ReturnValue,
        None,
    )
    .map(|placement| placement.suggested_test_name))
}

#[test]
fn method_repair_card_requires_a_receiver_bound_to_the_owner_class() -> Result<(), String> {
    // #19942 / #11058: a bound construction keeps its card, on its own test.
    assert_eq!(
        target_placement(
            TARGET_OWNER,
            "from src.target import Target\n\ndef test_bound():\n    assert Target().is_dir()\n\ndef test_fixture(tmp_path):\n    assert tmp_path.is_dir()\n",
        )?,
        Some("test_bound".to_string())
    );
    // A fixture receiver is not the owner's class: no card.
    assert_eq!(
        target_placement(
            TARGET_OWNER,
            "from src.target import Target\n\ndef test_fixture(tmp_path):\n    assert tmp_path.is_dir()\n",
        )?,
        None
    );
    Ok(())
}

#[test]
fn method_repair_card_withheld_when_the_class_is_rewritten() -> Result<(), String> {
    // #19942: the method, `__new__`, a package `__init__` rewrite, or an
    // unrelated attribute write, read through the shared workspace pass.
    for (owner_source, blocked) in [
        (TARGET_OWNER, false),
        (
            "class Target:\n    def is_dir(self) -> bool:\n        return True\n\n\nTarget.is_dir = lambda self: False\n",
            true,
        ),
        (
            "class Target:\n    def is_dir(self) -> bool:\n        return True\n\n\ndef _new(cls):\n    return object.__new__(cls)\n\n\nTarget.__new__ = _new\n",
            true,
        ),
        // Control: an unrelated attribute write keeps the card.
        (
            "class Target:\n    def is_dir(self) -> bool:\n        return True\n\n\nTarget.other = 1\n",
            false,
        ),
    ] {
        let mut owners = extract_owners(Path::new("src/target.py"), owner_source);
        mark_repair_blocked_by_class_rewrite(&mut owners, &|path| {
            (path == Path::new("src/target.py")).then_some(owner_source)
        });
        let owner = owners
            .iter()
            .find(|owner| owner.qualified_name == "Target.is_dir")
            .ok_or("expected the Target.is_dir owner")?;
        assert_eq!(
            owner.class_facts.repair_blocked_by_class_rewrite, blocked,
            "{owner_source}"
        );
        let placed = target_placement(
            owner_source,
            "from src.target import Target\n\ndef test_bound():\n    assert Target().is_dir()\n",
        )?;
        // `target_placement` re-extracts without the workspace pass, so the
        // blocked cases are asserted through the flag above; the unblocked
        // shapes keep their card here.
        if !blocked {
            assert_eq!(placed, Some("test_bound".to_string()));
        }
    }
    // With the flag set, a bound receiver still gets no card.
    let mut owners = extract_owners(Path::new("src/target.py"), TARGET_OWNER);
    let owner = owners
        .iter_mut()
        .find(|owner| owner.qualified_name == "Target.is_dir")
        .ok_or("expected the Target.is_dir owner")?;
    owner.class_facts.repair_blocked_by_class_rewrite = true;
    let tests = extract_tests(
        Path::new("tests/test_target.py"),
        "from src.target import Target\n\ndef test_bound():\n    assert Target().is_dir()\n",
    );
    let candidates = [PythonRelatedCandidate {
        test: &tests[0],
        relation: PythonRelationKind::SyntacticCall,
        forwarder: None,
    }];
    assert_eq!(
        python_repair_placement(
            &ExposureClass::WeaklyExposed,
            Some(owner),
            &candidates,
            &ProbeFamily::ReturnValue,
            None,
        ),
        None
    );
    Ok(())
}

#[test]
fn method_repair_card_withheld_for_a_package_init_rewrite() -> Result<(), String> {
    // #19942: `pkg/__init__.py` replaces the method of a class in `pkg/impl.py`.
    let owner_source = "class Packaged:\n    def is_dir(self) -> bool:\n        return True\n";
    let init_source = "from .impl import Packaged\n\nPackaged.is_dir = lambda self: False\n";
    let mut owners = extract_owners(Path::new("pkg/impl.py"), owner_source);
    mark_repair_blocked_by_class_rewrite(&mut owners, &|path| {
        if path == Path::new("pkg/impl.py") {
            Some(owner_source)
        } else if path == Path::new("pkg/__init__.py") {
            Some(init_source)
        } else {
            None
        }
    });
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Packaged.is_dir")
        .ok_or("expected the Packaged.is_dir owner")?;
    assert!(owner.class_facts.repair_blocked_by_class_rewrite);
    Ok(())
}

#[test]
fn a_rebound_expected_class_name_may_still_catch_the_raise() -> Result<(), String> {
    // #19813: the test module may bind `IndexError` to something else, so
    // its assertion is not known to miss a `ValueError` raise.
    let value_error: Vec<String> = ["ValueError", "Exception", "BaseException"]
        .map(String::from)
        .to_vec();
    for prefix in [
        "IndexError = ValueError\n",
        "from errors import IndexError\n",
        "from errors import *\n",
        "class IndexError(ValueError):\n    pass\n",
    ] {
        let source = format!("{prefix}{OTHER_CLASS_TESTS}");
        assert_eq!(
            first_placement(&source, &value_error)?,
            Some("test_rejects_an_end_past_the_region".to_string()),
            "{prefix}"
        );
    }
    Ok(())
}

#[test]
fn method_placement_requires_a_call_on_the_changed_owner() -> Result<(), String> {
    use super::super::owners_tests::extract_owners;
    let owners = extract_owners(
        Path::new("rules.py"),
        "class Target:\n    def total(self, n):\n        return n + 1\n",
    );
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("missing Target.total")?;
    let tests = extract_tests(
        Path::new("tests/test_rules.py"),
        "from rival import Target as Other\nfrom rules import Target as Local\n\n\ndef test_other():\n    assert Other().total(8)\n\n\ndef test_bound():\n    subject = Local()\n    assert subject.total(8)\n",
    );
    let rows: Vec<_> = tests
        .iter()
        .map(|test| PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(
        python_repair_placement_on(
            &ExposureClass::WeaklyExposed,
            &rows[..1],
            Some(owner),
            false
        )
        .is_none()
    );
    let placement =
        python_repair_placement_on(&ExposureClass::WeaklyExposed, &rows, Some(owner), false)
            .ok_or("the later bound test should retain the route")?;
    assert_eq!(
        placement.suggested_test_node_id.as_deref(),
        Some("tests/test_rules.py::test_bound")
    );
    Ok(())
}

const BOUND_AND_UNBOUND_ERROR_TESTS: &str = "import pytest\nfrom rival import Target as Other\nfrom rules import Target as Local\n\n\ndef test_unbound_value_error():\n    with pytest.raises(ValueError):\n        Other().total(8)\n\n\ndef test_unbound_index_error():\n    with pytest.raises(IndexError):\n        Other().total(8)\n\n\ndef test_bound_plain():\n    subject = Local()\n    assert subject.total(8)\n\n\ndef test_bound_index_error():\n    subject = Local()\n    with pytest.raises(IndexError):\n        subject.total(8)\n";

fn method_error_placement(
    names: &[&str],
    raised: Option<&[String]>,
) -> Result<Option<String>, String> {
    use super::super::owners_tests::extract_owners;
    let owners = extract_owners(
        Path::new("rules.py"),
        "class Target:\n    def total(self, n):\n        raise ValueError(n)\n",
    );
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("missing Target.total")?;
    let tests = extract_tests(
        Path::new("tests/test_rules.py"),
        BOUND_AND_UNBOUND_ERROR_TESTS,
    );
    let mut candidates = Vec::new();
    for name in names {
        let test = tests
            .iter()
            .find(|test| test.name == *name)
            .ok_or_else(|| format!("missing test {name}"))?;
        candidates.push(PythonRelatedCandidate {
            test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        });
    }
    Ok(python_repair_placement(
        &ExposureClass::WeaklyExposed,
        Some(owner),
        &candidates,
        &ProbeFamily::ErrorPath,
        raised,
    )
    .map(|placement| placement.suggested_test_name))
}

#[test]
fn error_path_selection_composes_with_the_bound_receiver_filter() -> Result<(), String> {
    // #11058, #18811, #19813. The receiver filter runs before error-path
    // selection: a test that does not call the owner's method on the owner's
    // class is not evidence either way, so it neither wins nor vetoes.
    let value_error: Vec<String> = ["ValueError", "Exception", "BaseException"]
        .map(String::from)
        .to_vec();
    // (a) An exception test on an unbound receiver (`Other` is another
    // class) does not pre-empt the bound test, although error-path selection
    // alone prefers exception tests.
    assert_eq!(
        method_error_placement(&["test_unbound_value_error", "test_bound_plain"], None)?,
        Some("test_bound_plain".to_string())
    );
    assert_eq!(
        method_error_placement(
            &["test_unbound_value_error", "test_bound_plain"],
            Some(&value_error)
        )?,
        Some("test_bound_plain".to_string())
    );
    // Control: the unbound exception test alone has no route at all.
    assert_eq!(
        method_error_placement(&["test_unbound_value_error"], Some(&value_error))?,
        None
    );
    // (b) The #19813 rule still holds for a bound test: its `IndexError`
    // cannot catch the `ValueError` raise, and the unbound test is no
    // substitute, so there is no placement.
    assert_eq!(
        method_error_placement(
            &["test_bound_index_error", "test_unbound_value_error"],
            Some(&value_error)
        )?,
        None
    );
    // (c) An unbound exception test is dropped by the receiver filter before
    // selection, so its exception assertion does not veto the bound plain test.
    assert_eq!(
        method_error_placement(
            &["test_unbound_index_error", "test_bound_plain"],
            Some(&value_error)
        )?,
        Some("test_bound_plain".to_string())
    );
    Ok(())
}
