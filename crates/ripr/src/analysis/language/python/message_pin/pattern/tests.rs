#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::assertion_selection::PythonAssertionFocus;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::super::python_message_pin_gap;
use super::*;
use std::path::Path;

fn found(pattern: &str, message: &str) -> Option<bool> {
    let message: Vec<char> = message.chars().collect();
    Pattern::read(pattern).map(|pattern| pattern.matches(&message))
}

fn may(pattern: &str, message: &str) -> Option<bool> {
    let message: Vec<char> = message.replace('#', "\u{E000}").chars().collect();
    Pattern::read(pattern).map(|pattern| pattern.may_match_text(&message))
}

/// Every answer here is that of Python's `re.search`.
#[test]
fn a_pattern_is_found_where_re_search_finds_it() {
    for (pattern, message, expected) in [
        ("", "any", true),
        ("a.c", "xabcx", true),
        ("a.c", "a\nc", false),
        (r"f\(\) got", "f() got one", true),
        (r"f\(\) got", "f got one", false),
        (r"value\.", "value. Use", true),
        (r"value\.", "value, Use", false),
        ("bad.*value", "a bad old value", true),
        ("bad.*value", "bad\nvalue", false),
        ("bad.*?value", "bad value", true),
        (r"bad \d+", "bad 12", true),
        (r"bad \d+", "bad x", false),
        (r"\w+=\S", "a_1=b", true),
        (r"\w+=\S", "a_1= b", false),
        (r"a\sb", "a\tb", true),
        (r"\D\W", "1 x!", true),
        ("^bad", "bad", true),
        ("^bad", "a bad", false),
        ("bad$", "bad\n", true),
        ("bad$", "bad one", false),
        (r"bad\Z", "bad\n", false),
        (r"\Abad\Z", "bad", true),
        ("[Bb]ad", "a Bad", true),
        ("[^b]ad", "bad", false),
        ("[a-c]{2}d", "xbcd", true),
        ("[a-c]{2}d", "xcd", false),
        ("[]x]", "]", true),
        ("[a-]", "-", true),
        (r"[\d.]+$", "v1.2", true),
        ("ab{1,2}c", "abbc", true),
        ("ab{1,2}c", "abbbc", false),
        ("ab{2,}c", "abbbc", true),
        ("ab{,1}c", "ac", true),
        ("ab?c", "ac", true),
        ("a{x}", "a{x}", true),
        ("a}]", "a}]", true),
        ("(bad) (?:value)", "bad value", true),
        ("é+", "éé", true),
    ] {
        assert_eq!(
            found(pattern, message),
            Some(expected),
            "{pattern}: {message}"
        );
    }
}

/// Python finds `\d` in `٣` and not in `²`; neither answer is given here.
#[test]
fn a_character_only_python_can_class_leaves_the_pattern_open() {
    for (pattern, message) in [
        (r"power \d", "power ²"),
        (r"power \d", "power ½"),
        (r"power \d", "power ٣"),
        (r"power [^\d]", "power ²"),
        (r"power [\d.]", "power ²"),
        (r"a\wb", "a\u{345}b"),
    ] {
        assert_eq!(found(pattern, message), Some(false), "{pattern}: {message}");
        assert_eq!(may(pattern, message), Some(true), "{pattern}: {message}");
    }
    assert_eq!(found(r"power [\d²]", "power ²"), Some(true));
    assert_eq!(found(r"na\wve", "naïve"), Some(true));
}

#[test]
fn other_syntax_is_not_read() {
    for pattern in [
        "a|b", "(a)+", "(ab){2}", "(?i)a", "(?=a)", "(?P<n>a)", r"\bword", r"(a)\1", r"\x41", "(a",
        "a)", "[a", "*a", "a**", "a*+", "a{2}{3}", "^*", r"a\", "[b-a]", "a{3,2}", "a{9999}",
    ] {
        assert_eq!(Pattern::read(pattern), None, "{pattern}");
    }
}

#[test]
fn a_value_may_give_part_of_a_match() {
    for (pattern, message, expected) in [
        (r"got \d+ items", "got # items", true),
        (r"got \d+$", "got #", true),
        (r"f\(x\)", "bad # one", false),
        ("bad.*end", "bad # one", true),
        ("[0-9]{3}", "bad # one", false),
        // Whether the message ends there is part of the text.
        (r"^\d+$", "#", true),
        (r"^\d+$", "# items", false),
        ("^zzz", "bad #", false),
        ("^zzz", "# bad", true),
    ] {
        assert_eq!(
            may(pattern, message),
            Some(expected),
            "{pattern}: {message}"
        );
    }
    assert_eq!(found("got.*items", "got \u{E000} items"), Some(false));
}

#[test]
fn a_pattern_that_fits_both_messages_is_a_gap_unless_the_error_is_read_again() -> Result<(), String>
{
    let source = "def check(s):\n    raise ValueError(\"f() got two\")\n";
    let owner = extract_owners(Path::new("subject.py"), source)
        .into_iter()
        .find(|owner| owner.name == "check")
        .ok_or("no owner")?;
    let (old, new) = (
        "    raise ValueError(\"f() got one\")",
        "    raise ValueError(\"f() got two\")",
    );
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    for (pattern, after, gap) in [
        (r#"r"f\(\) got""#, "", true),
        (r#"re.escape("f() got")"#, "", true),
        (r#"r"^f.*got \w+$""#, "", true),
        (r#"r"f\(\) got one""#, "", false),
        (r#"re.escape("got one")"#, "", false),
        (
            r#"r"f\(\) got""#,
            "    text = str(caught.value)\n    assert \"one\" in text\n",
            false,
        ),
        (r#""got|had""#, "", false),
    ] {
        let test = format!(
            "import re\n\nimport pytest\n\nfrom subject import check\n\n\ndef test_check():\n    with pytest.raises(ValueError, match={pattern}) as caught:\n        check(1)\n{after}"
        );
        let tests = extract_tests(Path::new("tests/test_check.py"), &test);
        let candidates = related_test_candidates(&owner, &tests);
        if candidates.is_empty() {
            return Err(format!("no related test for {pattern}"));
        }
        let found =
            python_message_pin_gap(new, Some(old), &owner, Some(source), 2, &candidates, &focus);
        assert_eq!(found.is_some(), gap, "{pattern} {after}");
    }
    Ok(())
}
