#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the changed lookup key gate (#20684): the edit is
//! discriminated only by a call that supplies one of the two keys.

use super::changed_key::ChangedKey;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::*;

const LOOKUP: &str = "x + kwargs.get('pad', 0)";

/// The class of `source` once its one `'pad'` lookup reads `'padx'`, under
/// one test function with this body.
fn class_of(source: &str, body: &str) -> Result<Finding, String> {
    let (line, old) = source
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains("get('pad'") || text.contains("pop('pad'"))
        .ok_or("the owner needs the changed lookup")?;
    let new = old.replace("('pad'", "('padx'");
    let edited = source.replace(old, &new);
    let owners = extract_owners(Path::new("src/text.py"), &edited);
    let tests = extract_tests(
        Path::new("tests/test_text.py"),
        &format!("from src.text import f\n\n\ndef test_f():\n    {body}\n"),
    );
    classify_change_with_source(
        Path::new("src/text.py"),
        line + 1,
        &new,
        Some(old),
        &owners,
        &tests,
        Some(&edited),
    )
    .ok_or_else(|| "a lookup change should classify".to_string())
}

fn keyword_owner(body: &str) -> String {
    format!("def f(x, **kwargs):\n{body}    return {LOOKUP}\n")
}

#[test]
fn a_key_no_call_supplies_is_not_exposed() -> Result<(), String> {
    let local = "def f(x, **kwargs):\n    pad = kwargs.get('pad', 0)\n    return x + pad\n";
    let earlier = keyword_owner(
        "    if 'neg' in kwargs:\n        x = -x\n    fill = kwargs.pop('fill', 0)\n    x += fill\n",
    );
    let popped = keyword_owner("").replace("get(", "pop(");
    let dict = "def f(d):\n    return d.get('pad', 0)\n";
    for (source, body) in [
        (keyword_owner("").as_str(), "assert f(1) == 1"),
        (keyword_owner("").as_str(), "assert f(1, other=2) == 1"),
        (local, "assert f(1) == 1"),
        (earlier.as_str(), "assert f(1, fill=2) == 3"),
        (popped.as_str(), "assert f(1) == 1"),
        (dict, "assert f({}) == 0"),
        (dict, "assert f({'q': 1}) == 0"),
    ] {
        let finding = class_of(source, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{source}{body}"
        );
        let missing = finding.missing.join("\n");
        let named = if source == dict {
            "`d` with the key 'pad' or 'padx'"
        } else {
            "the keyword `pad` or `padx`"
        };
        assert!(missing.contains(named), "{missing}");
    }
    Ok(())
}

#[test]
fn a_call_that_supplies_either_key_keeps_the_credit() -> Result<(), String> {
    let dict = "def f(d):\n    return d.get('pad', 0)\n";
    for (source, body) in [
        (keyword_owner("").as_str(), "assert f(1, pad=2) == 3"),
        (keyword_owner("").as_str(), "assert f(1, padx=2) == 1"),
        (
            keyword_owner("").as_str(),
            "assert f(1) == 1\n    assert f(1, pad=2) == 3",
        ),
        (dict, "assert f({'pad': 1}) == 1"),
        (dict, "assert f({'padx': 1}) == 0"),
    ] {
        let finding = class_of(source, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{source}{body}");
    }
    Ok(())
}

#[test]
fn a_key_the_reader_cannot_place_keeps_the_credit() -> Result<(), String> {
    let dict = "def f(d):\n    return d.get('pad', 0)\n";
    for (source, body) in [
        // The call hides its keywords.
        (
            keyword_owner(""),
            "opts = {'pad': 5}\n    assert f(1, **opts) == 6",
        ),
        // The body puts the key in, or may.
        (keyword_owner("    kwargs['pad'] = 5\n"), "assert f(1) == 6"),
        (
            keyword_owner("    kwargs.setdefault('fill', 5)\n"),
            "assert f(1) == 1",
        ),
        (
            keyword_owner("    opts = kwargs\n    opts['pad'] = 5\n"),
            "assert f(1) == 6",
        ),
        (
            keyword_owner("    kwargs = dict(kwargs, pad=5)\n"),
            "assert f(1) == 6",
        ),
        // The test binds the dict to a name.
        (dict.to_string(), "d = {'pad': 5}\n    assert f(d) == 5"),
        // The mapping is a module value.
        (
            "kwargs = {'pad': 5}\n\n\ndef f(x):\n    return x + kwargs.get('pad', 0)\n".to_string(),
            "assert f(1) == 6",
        ),
    ] {
        let finding = class_of(&source, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{source}{body}");
    }
    Ok(())
}

#[test]
fn only_a_lone_string_key_of_a_lookup_with_a_fallback_is_read() {
    let read = |old: &str, new: &str| ChangedKey::of(old, new).is_some();
    assert!(read("a = d.get('k')", "a = d.get('j')"));
    assert!(read("a = d.pop('k', None)", "a = d.pop('j', None)"));
    // A missing key raises, and the message names it.
    assert!(!read("a = d.pop('k')", "a = d.pop('j')"));
    assert!(!read("a = d['k']", "a = d['j']"));
    // One key under two quote styles, an f-string key, a second edit, a
    // receiver that is not a bare name, another method.
    assert!(!read("a = d.get('k')", "a = d.get(\"k\")"));
    assert!(!read("a = d.get(f'k')", "a = d.get(f'j')"));
    assert!(!read("a = d.get('k', 0)", "a = d.get('j', 1)"));
    assert!(!read("a = o.d.get('k')", "a = o.d.get('j')"));
    assert!(!read(
        "a = d.setdefault('k', 0)",
        "a = d.setdefault('j', 0)"
    ));
}
