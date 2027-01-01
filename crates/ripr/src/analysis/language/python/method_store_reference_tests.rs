//! A store or delete target is not a reference to a method owner (#19506):
//! `Version.bump = staticmethod(...)` replaces the method without running it,
//! so file-name proximity must not relate the test.

use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::{apply_class_facts, related_test_candidates};
use super::{PythonOwner, PythonTest};
use std::path::Path;

type Check = Result<(), String>;

const VERSION: &str = "class Version:\n    def __init__(self, n):\n        self.n = n\n\n    @staticmethod\n    def bump(n):\n        return n + 1\n\n    def next(self):\n        return Version(Version.bump(self.n))\n";

fn owners() -> Vec<PythonOwner> {
    let mut owners = extract_owners(Path::new("version.py"), VERSION);
    apply_class_facts(&mut owners);
    owners
}

fn one_test(body: &str) -> Result<Vec<PythonTest>, String> {
    let src = format!("from version import Version\n\n\ndef test_b():\n{body}\n");
    let tests = extract_tests(Path::new("tests/test_version.py"), &src);
    if tests.len() == 1 {
        Ok(tests)
    } else {
        Err(format!(
            "fixture must parse exactly one test, got {}",
            tests.len()
        ))
    }
}

fn relation(body: &str) -> Result<Option<&'static str>, String> {
    let owners = owners();
    let owner = owners
        .iter()
        .find(|owner| owner.name == "bump")
        .ok_or("owner bump must be extracted")?;
    let tests = one_test(body)?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation.as_str()))
}

#[test]
fn given_only_a_store_or_delete_target_then_the_test_does_not_relate() -> Check {
    for body in [
        "    Version.bump = staticmethod(lambda n: 0)\n    assert 1 == 1",
        "    v = Version(1)\n    v.bump = None\n    assert v.n == 1",
        "    Version.bump += 1\n    assert 1 == 1",
        "    del Version.bump\n    assert 1 == 1",
        "    import version\n    version.Version.bump = None\n    assert 1 == 1",
    ] {
        assert_eq!(relation(body)?, None, "{body}");
    }
    Ok(())
}

#[test]
fn given_a_read_of_the_attribute_then_the_name_heuristic_is_kept() -> Check {
    for body in [
        // A plain read, and a comparison (`==` is not an assignment).
        "    assert Version.bump is not None",
        "    assert Version.bump == Version.bump",
        // The right-hand side of a store reads the attribute.
        "    saved = Version.bump\n    assert saved is not None",
        "    other.bump = Version.bump\n    assert 1 == 1",
        // A read elsewhere in the body beside a store.
        "    Version.bump = staticmethod(lambda n: 0)\n    assert Version.bump is not None",
        // A delete through the attribute's value reads the attribute.
        "    del Version.bump.cache\n    assert 1 == 1",
        "    del Version.bump[0]\n    assert 1 == 1",
        // A debug f-string field on its own line reads the attribute.
        "    label = f\"\"\"method: {\n    Version.bump =!r}\"\"\"\n    assert label",
        "    label = f\"\"\"method: {\n    Version.bump = }\"\"\"\n    assert label",
        // Not the statement's target: an argument and a condition.
        "    seen = [Version.bump]\n    assert seen",
        "    if Version.bump == 1:\n        pass\n    assert 1 == 1",
    ] {
        assert_eq!(relation(body)?, Some("same_stem"), "{body}");
    }
    Ok(())
}

#[test]
fn given_a_call_of_the_method_then_the_call_relation_is_unchanged() -> Check {
    assert_eq!(
        relation("    assert Version.bump(1) == 2")?,
        Some("syntactic_call")
    );
    Ok(())
}

#[test]
fn given_the_target_text_in_a_string_or_comment_then_nothing_changes() -> Check {
    assert_eq!(
        relation("    note = \"Version.bump = 1\"  # del Version.bump\n    assert note")?,
        None
    );
    Ok(())
}
