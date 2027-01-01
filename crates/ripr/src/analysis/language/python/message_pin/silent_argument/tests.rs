#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! The rows were compared with real `pytest` runs of both versions: a gap
//! passes on both.

use super::super::super::assertion_selection::PythonAssertionFocus;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::python_silent_argument_gap;
use std::path::Path;

const CLASS: &str = "class NotFound(Exception):\n    def __init__(self, msg, status=404):\n        super().__init__(msg)\n        self.status = status\n";
const OLD: &str = "        raise NotFound(\"no key\", status=404)";
const NEW: &str = "        raise NotFound(\"no key\", status=410)";

/// What the edit of the `raise` sets apart, when the tests do not read it.
fn gap(class: &str, old: &str, new: &str, test: &str) -> Result<Option<String>, String> {
    let source =
        format!("{class}\n\ndef find(key):\n    if key != \"a\":\n{new}\n    return key\n");
    let owners = extract_owners(Path::new("subject.py"), &source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "find")
        .ok_or("no owner")?;
    let line = 1 + source
        .lines()
        .position(|line| line == new)
        .ok_or("no changed line")?;
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    let test = format!("import pytest\n\nfrom subject import NotFound, find\n\n\n{test}");
    let tests = extract_tests(Path::new("tests/test_find.py"), &test);
    let candidates = related_test_candidates(owner, &tests);
    if candidates.is_empty() {
        return Err(format!("no related test: {test}"));
    }
    Ok(python_silent_argument_gap(
        (new, Some(old)),
        owner,
        Some(&source),
        line,
        &candidates,
        &focus,
        (&owners, &tests),
    )
    .map(|gap| gap.discriminator))
}

fn caught(after: &str) -> String {
    format!(
        "def test_find():\n    with pytest.raises(NotFound, match=\"no key\") as error:\n        find(\"z\")\n{after}"
    )
}

#[test]
fn a_test_that_reads_only_the_message_is_a_gap() -> Result<(), String> {
    let expected = Some("exception attribute `status`".to_string());
    for after in [
        "",
        "    assert str(error.value) == \"no key\"\n",
        "    assert error.value.args == (\"no key\",)\n",
        "    assert isinstance(error.value, NotFound)\n",
        "    assert find(\"a\") == \"a\"\n",
    ] {
        assert_eq!(gap(CLASS, OLD, NEW, &caught(after))?, expected, "{after}");
    }
    let base = CLASS.replace("NotFound", "AppError") + "\n\nclass NotFound(AppError):\n    pass\n";
    assert_eq!(gap(&base, OLD, NEW, &caught(""))?, expected);
    let positional = |line: &str| line.replace("status=", "");
    assert_eq!(
        gap(CLASS, &positional(OLD), &positional(NEW), &caught(""))?,
        expected
    );
    Ok(())
}

#[test]
fn a_test_that_may_read_the_attribute_is_no_gap() -> Result<(), String> {
    for test in [
        caught("    assert error.value.status == 404\n"),
        caught("    err = error.value\n    assert err.status == 404\n"),
        caught("    assert vars(error.value) == {\"status\": 404}\n"),
        caught("    check(error.value)\n"),
        caught("    assert f\"{error.value.status}\" == \"404\"\n"),
        caught("").replace("match=\"no key\"", "match=\"no key\", check=is_404"),
        // Another test reads the attribute, or a function that catches it.
        caught("")
            + "\n\ndef test_status():\n    with pytest.raises(NotFound) as error:\n        find(\"z\")\n    assert error.value.status == 404\n",
        caught("")
            + "\n\ndef test_caught():\n    try:\n        find(\"z\")\n    except NotFound as error:\n        assert error.status == 404\n",
        // The block runs something else.
        caught("").replace("find(\"z\")", "load(find)"),
    ] {
        assert_eq!(gap(CLASS, OLD, NEW, &test)?, None, "{test}");
    }
    Ok(())
}

#[test]
fn a_test_of_a_caller_that_reads_the_attribute_is_no_gap() -> Result<(), String> {
    let module = format!(
        "{CLASS}\n\ndef api(key):\n    try:\n        return find(key)\n    except NotFound as error:\n        return error.status\n"
    );
    let test = caught("") + "\n\ndef test_api():\n    assert api(\"z\") == 404\n";
    let test = test.replace(
        "def test_find",
        "from subject import api\n\n\ndef test_find",
    );
    assert_eq!(gap(&module, OLD, NEW, &test)?, None);
    // No test calls it.
    assert!(gap(&module, OLD, NEW, &caught(""))?.is_some());
    Ok(())
}

#[test]
fn a_class_that_does_more_with_the_argument_is_no_gap() -> Result<(), String> {
    for class in [
        // The text, `args` or another attribute holds it.
        CLASS.replace("(msg)", "(msg, status)"),
        CLASS.replace("        super().__init__(msg)\n", ""),
        format!("{CLASS}        self.gone = status == 410\n"),
        format!("{CLASS}\n    def __str__(self):\n        return str(self.status)\n"),
        format!("{CLASS}\n    def __str__(self):\n        return str(vars(self))\n"),
        // It may be refused.
        format!("{CLASS}        if status > 404:\n            raise ValueError(status)\n"),
        // The class is not read.
        CLASS.replace("(Exception)", "(OSError)"),
        CLASS.replace("(Exception)", "(errors.Base)"),
        CLASS.replace("status=404", "status=404, **more"),
        format!("@register\n{CLASS}"),
    ] {
        assert_eq!(gap(&class, OLD, NEW, &caught(""))?, None, "{class}");
    }
    Ok(())
}

#[test]
fn an_edit_of_anything_else_is_no_gap() -> Result<(), String> {
    for (old, new) in [
        (OLD, NEW.replace("no key", "no such key")),
        (OLD, OLD.replace("no key", "no such key")),
        (OLD, NEW.replace("410", "code()")),
        (OLD, NEW.replace("NotFound", "Missing")),
        (OLD, format!("{NEW} from None")),
        // The default is the same value.
        (OLD, OLD.replace(", status=404", "")),
    ] {
        assert_eq!(gap(CLASS, old, &new, &caught(""))?, None, "{new}");
    }
    Ok(())
}
