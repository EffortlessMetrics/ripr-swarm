use super::super::assertion_selection::PythonAssertionFocus;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::probe_shape::classify_probe_shape;
use super::super::related_tests::related_test_candidates;
use super::*;
use crate::domain::ProbeFamily;

fn owner_from(source: &str) -> PythonOwner {
    let owners: Vec<_> = extract_owners(Path::new("subject.py"), source)
        .into_iter()
        .filter(|owner| owner.name == "check")
        .collect();
    assert_eq!(owners.len(), 1, "{source}");
    owners[0].clone()
}

const MULTILINE_RAISE_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\"
        )
";

const MULTILINE_RAISE_SUBJECT_COMMA: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\",
        )
";

const IMPLICIT_CONCAT_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at least zero\"
            \" suffix\"
        )
";

const TRAILING_ARG_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\",
            1
        )
";

const KEYWORD_MESSAGE_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            msg=\"negative value: must be at most zero\"
        )
";

const RAISE_FROM_SUBJECT: &str = "def check(x):
    if x:
        raise ValueError(
            \"negative value: must be at most zero\"
        ) from err
";

const NON_RAISE_OPEN_SUBJECT: &str = "def check(x):
    if x:
        x = ValueError(
            \"negative value: must be at most zero\"
        )
";

const PYTEST_SHARED_MATCH: &str = "import pytest

from subject import check

def test_check():
    with pytest.raises(ValueError, match=\"negative value\"):
        check(True)
";

const PYTEST_DISTINGUISHING_MATCH: &str = "import pytest

from subject import check

def test_check():
    with pytest.raises(ValueError, match=\"must be at most\"):
        check(True)
";

fn multiline_owner() -> (&'static str, PythonOwner) {
    (MULTILINE_RAISE_SUBJECT, owner_from(MULTILINE_RAISE_SUBJECT))
}

#[test]
fn multiline_raise_message_line_classifies_as_predicate() {
    let (family, _) = classify_probe_shape("    \"negative value: must be at most zero\"");
    assert_eq!(family, ProbeFamily::Predicate);
}

#[test]
fn changed_message_reads_multiline_raise_literal_with_and_without_trailing_comma() {
    let (source, owner) = multiline_owner();
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    assert_eq!(
        changed_message(new, old, &owner, Some(source), 4),
        Some((
            "ValueError".to_string(),
            "negative value: must be at least zero".to_string(),
            "negative value: must be at most zero".to_string(),
            3,
        ))
    );
    let source_comma = MULTILINE_RAISE_SUBJECT_COMMA;
    let owner_comma = owner_from(source_comma);
    let old_comma = "            \"negative value: must be at least zero\",";
    let new_comma = "            \"negative value: must be at most zero\",";
    assert_eq!(
        changed_message(new_comma, old_comma, &owner_comma, Some(source_comma), 4),
        Some((
            "ValueError".to_string(),
            "negative value: must be at least zero".to_string(),
            "negative value: must be at most zero".to_string(),
            3,
        ))
    );
}

#[test]
fn changed_message_rejects_non_multiline_raise_literal_lines() {
    let (source, owner) = multiline_owner();
    let resolve = |new: &str, old: &str, line: usize, src: &str, own: &PythonOwner| {
        changed_message(new, old, own, Some(src), line)
    };
    let base_old = "            \"negative value: must be at least zero\"";
    let base_new = "            \"negative value: must be at most zero\"";
    for (new, old, line, src) in [
        (
            "            f\"negative value: must be at most zero\"",
            base_old,
            4,
            source,
        ),
        (
            "            b\"negative value: must be at most zero\"",
            base_old,
            4,
            source,
        ),
        (
            "            \"negative value: must be at least zero\"",
            "            \"negative value: must be at least\"",
            4,
            IMPLICIT_CONCAT_SUBJECT,
        ),
        (base_new, base_old, 4, TRAILING_ARG_SUBJECT),
        (base_new, base_old, 4, KEYWORD_MESSAGE_SUBJECT),
        (base_new, base_old, 4, RAISE_FROM_SUBJECT),
        (base_new, base_old, 4, NON_RAISE_OPEN_SUBJECT),
        (base_new, base_old, 99, source),
    ] {
        let own = owner_from(src);
        assert_eq!(resolve(new, old, line, src, &own), None, "{src}");
    }
    assert_eq!(
        changed_message(base_new, base_old, &owner, None, 4),
        None,
        "owner_source None"
    );
    assert_eq!(
        changed_message(base_new, base_old, &owner, Some(source), 3),
        None,
        "changed line is the opening raise"
    );
}

#[test]
fn python_message_pin_gap_reads_multiline_raise_literal_edit() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = PYTEST_SHARED_MATCH;
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    assert!(!candidates.is_empty());
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    let gap = python_message_pin_gap(
        new,
        Some(old),
        &owner,
        Some(subject),
        4,
        &candidates,
        &focus,
    );
    assert!(
        gap.as_ref().is_some_and(|gap| {
            gap.reason.contains("ValueError") && gap.reason.contains("negative value")
        }),
        "multiline message-only edit under shared match pattern"
    );
}

#[test]
fn python_message_pin_gap_fails_open_when_match_pattern_distinguishes_messages() {
    let subject = MULTILINE_RAISE_SUBJECT;
    let owner = owner_from(subject);
    let test_source = PYTEST_DISTINGUISHING_MATCH;
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let candidates = related_test_candidates(&owner, &tests);
    let old = "            \"negative value: must be at least zero\"";
    let new = "            \"negative value: must be at most zero\"";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    assert!(
        python_message_pin_gap(
            new,
            Some(old),
            &owner,
            Some(subject),
            4,
            &candidates,
            &focus,
        )
        .is_none()
    );
}

#[test]
fn pattern_matches_reads_literals_and_the_dot_wildcard() {
    assert!(pattern_matches(
        "negative value",
        "negative value: must be positive"
    ));
    assert!(pattern_matches("", "anything"));
    assert!(pattern_matches("a.c", "xxabcxx"));
    assert!(!pattern_matches("a.c", "ac"));
    assert!(!pattern_matches("must be at least", "must be at most zero"));
    // Regex syntax is not evaluated.
    for pattern in [
        "a|b", "^a", "a$", "a*", "a+", "a?", "a{2}", "[a]", "(a)", "\\d",
    ] {
        assert!(!pattern_matches(pattern, "a"), "{pattern}");
    }
}

#[test]
fn single_raise_message_reads_only_one_literal_argument() {
    assert_eq!(
        single_raise_message("    raise ValueError(\"bad\")"),
        Some(("ValueError".to_string(), "bad".to_string()))
    );
    for line in [
        "raise ValueError",
        "raise ValueError(\"a\", \"b\")",
        "raise ValueError(f\"bad {x}\")",
        "raise ValueError(msg)",
        "raise ValueError(\"a\") from err",
        "raise ValueError(\"a\", code=1)",
        "return ValueError(\"a\")",
    ] {
        assert_eq!(single_raise_message(line), None, "{line}");
    }
}

#[test]
fn assigned_message_reads_only_one_name_and_literal() {
    assert_eq!(
        assigned_message("    msg = \"bad\""),
        Some(("msg".to_string(), "bad".to_string()))
    );
    for line in [
        "msg = bad",
        "msg = f\"bad {x}\"",
        "a = b = \"bad\"",
        "self.msg = \"bad\"",
        "msg += \"bad\"",
        "msg: str = \"bad\"",
        "raise ValueError(\"bad\")",
    ] {
        assert_eq!(assigned_message(line), None, "{line}");
    }
}

#[test]
fn raised_through_local_resolves_only_a_single_raise_of_the_name() {
    let owner = |source: &str| {
        super::super::owners_tests::extract_owners(Path::new("src/subject.py"), source)
            .into_iter()
            .next()
    };
    let resolve = |source: &str| {
        let owner = owner(source)?;
        raised_through_local(&owner, source, 3, "msg")
    };
    assert_eq!(
        resolve("def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg)\n"),
        Some(("KeyError".to_string(), 4))
    );
    for source in [
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg)\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        print(msg)\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg + \"b\")\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        raise KeyError(msg=msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        vars()\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n    return msg\n",
        // A walrus, for-target, with-target, except-target or augmented
        // rebind adds a mention, so the name stays unresolved.
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        (msg := other())\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        for msg in items():\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        with ctx() as msg:\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        try:\n            go()\n        except Oops as msg:\n            pass\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        msg += \"b\"\n        raise KeyError(msg)\n",
        // A comment or string mention is counted too (fail closed).
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        # msg is shown to the user\n        raise KeyError(msg)\n",
        "def f(arg):\n    if arg:\n        msg = \"a\"\n        note = \"see msg\"\n        raise KeyError(msg)\n",
    ] {
        assert_eq!(resolve(source), None, "{source}");
    }
}

#[test]
fn same_message_sibling_reads_version_conditional_owner_body() {
    let source = "import sys

if sys.version_info >= (3, 0):
    def check(x):
        if x < 0:
            raise ValueError(\"negative value: must be at most zero\")
        if x > 9:
            raise ValueError(\"negative value: must be at least zero\")
";
    let owner = owner_from(source);
    assert!(owner_has_same_message_sibling(
        &owner,
        Some(source),
        6,
        "ValueError",
        "negative value: must be at least zero"
    ));
}

#[test]
fn same_message_sibling_reads_a_chained_sibling_raise() {
    // `from None` / `from err` leave the raised type and message unchanged, so
    // a chained sibling still satisfies a stale `match=` pattern.
    for sibling in [
        "raise ValueError(\"negative value: must be at least zero\") from None",
        "raise ValueError(\"negative value: must be at least zero\") from err",
    ] {
        let source = format!(
            "def check(x, err=None):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        {sibling}\n"
        );
        let owner = owner_from(&source);
        assert!(
            owner_has_same_message_sibling(
                &owner,
                Some(&source),
                3,
                "ValueError",
                "negative value: must be at least zero"
            ),
            "{source}"
        );
    }
    // A chained sibling with a different message is still no sibling.
    let source = "def check(x):\n    if x < 0:\n        raise ValueError(\"negative value: must be at most zero\")\n    if x > 9:\n        raise ValueError(\"too large\") from None\n";
    let owner = owner_from(source);
    assert!(!owner_has_same_message_sibling(
        &owner,
        Some(source),
        3,
        "ValueError",
        "negative value: must be at least zero"
    ));
}

#[test]
fn owner_bound_to_local_reads_plain_owner_object_assignment() {
    let owner = owner_from("def check(x):\n    return x\n");
    assert!(owner_bound_to_local(
        &owner,
        "    helper = check\n    helper(10)\n"
    ));
    assert!(!owner_bound_to_local(&owner, "    check(10)\n"));
    assert!(!owner_bound_to_local(&owner, "    helper = check()\n"));
}

#[test]
fn literal_message_pattern_reads_both_assertion_forms() {
    assert_eq!(
        literal_message_pattern("pytest.raises(ValueError, match=\"bad\")"),
        Some("bad".to_string())
    );
    assert_eq!(
        literal_message_pattern("self.assertRaisesRegex(ValueError, 'bad', f, 1)"),
        Some("bad".to_string())
    );
    assert_eq!(
        literal_message_pattern("self.assertRaisesRegex(ValueError, expected_regex='bad')"),
        Some("bad".to_string())
    );
    for text in [
        "pytest.raises(ValueError)",
        "pytest.raises(ValueError, match=pattern)",
        "pytest.raises(ValueError, f, match=\"bad\")",
        "assert str(exc.value) == \"bad\"",
    ] {
        assert_eq!(literal_message_pattern(text), None, "{text}");
    }
}
