#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

const DATACLASS: &str = "from dataclasses import dataclass, field\n\n\n@dataclass\nclass Version:\n    patch: int\n    pre: str = field(default=\"\", compare=False)\n\n    def bump(self, token=\"rc\"):\n        return Version(self.patch, token + \".2\")\n";

const HAND_WRITTEN: &str = "class Version:\n    def __init__(self, patch, pre=\"\"):\n        self.patch = patch\n        self.pre = pre\n\n    def __eq__(self, other):\n        if not isinstance(other, Version):\n            return NotImplemented\n        return self.patch == other.patch\n\n    def bump(self, token=\"rc\"):\n        return Version(self.patch, token + \".2\")\n";

/// Classify the last line of `source` (which held `".1"` before) against one
/// assertion.
fn classify(source: &str, assertion: &str) -> Result<ExposureClass, String> {
    let line_text = source.lines().last().ok_or("the owner has lines")?;
    classify_edit(source, &line_text.replace("\".2\"", "\".1\""), assertion)
}

fn classify_edit(source: &str, old: &str, assertion: &str) -> Result<ExposureClass, String> {
    let file = Path::new("m.py");
    let line_text = source.lines().last().ok_or("the owner has lines")?;
    let owners = extract_owners(file, source);
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        &format!(
            "import unittest\nfrom m import Version\n\n\nclass VersionTest(unittest.TestCase):\n    def test_bump(self):\n        {assertion}\n"
        ),
    );
    classify_change_with_source(
        file,
        source.lines().count(),
        line_text,
        Some(old),
        &owners,
        &tests,
        Some(source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "the changed return must produce a finding".to_string())
}

#[test]
fn an_equality_that_leaves_the_changed_field_out_does_not_observe_it() -> Result<(), String> {
    for source in [
        DATACLASS.to_string(),
        DATACLASS.replace("@dataclass\n", "@dataclass(frozen=True)\n"),
        HAND_WRITTEN.to_string(),
        HAND_WRITTEN.replace(
            "self.patch == other.patch",
            "(self.patch,) == (other.patch,)",
        ),
        DATACLASS.replace("token + \".2\")", "pre=token + \".2\")"),
    ] {
        for assertion in [
            "assert Version(5).bump(\"rc\") == Version(5, \"rc.1\")",
            "assert Version(5, \"rc.1\") == Version(5).bump(\"rc\")",
            "self.assertEqual(Version(5).bump(\"rc\"), Version(5, \"rc.1\"))",
        ] {
            assert_eq!(
                classify(&source, assertion)?,
                ExposureClass::WeaklyExposed,
                "{source}{assertion}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_read_of_the_field_itself_keeps_the_credit() -> Result<(), String> {
    for source in [DATACLASS, HAND_WRITTEN] {
        for assertion in [
            "assert Version(5).bump(\"rc\").pre == \"rc.1\"",
            "assert repr(Version(5).bump(\"rc\")) == \"Version(patch=5, pre='rc.1')\"",
            "assert vars(Version(5).bump(\"rc\")) == {\"patch\": 5, \"pre\": \"rc.1\"}",
        ] {
            assert_eq!(
                classify(source, assertion)?,
                ExposureClass::Exposed,
                "{assertion}"
            );
        }
    }
    Ok(())
}

/// Each class compares the changed field, or may, so the whole-object
/// comparison keeps the reading it had.
#[test]
fn an_equality_that_may_see_the_field_keeps_the_credit() -> Result<(), String> {
    for source in [
        DATACLASS.replace(", compare=False", ""),
        DATACLASS.replace("compare=False", "compare=True"),
        // A base may bring its own `__eq__`, and a hook its own field.
        DATACLASS.replace("class Version:", "class Version(Base):"),
        DATACLASS.replace(
            "    def bump",
            "    def __post_init__(self):\n        self.patch = len(self.pre)\n\n    def bump",
        ),
        DATACLASS.replace(
            "import dataclass, field",
            "import dataclass\nfrom fields import field",
        ),
        HAND_WRITTEN.replace("other.patch\n", "other.patch and self.pre == other.pre\n"),
        // The comparison goes through something this reader does not follow.
        HAND_WRITTEN.replace("self.patch == other.patch", "vars(self) == vars(other)"),
        HAND_WRITTEN.replace("self.patch == other.patch", "self.key() == other.key()"),
        HAND_WRITTEN.replace(
            "self.pre = pre",
            "self.pre = pre\n        self.patch += len(pre)",
        ),
        // Without an `__eq__`, `==` compares identity.
        HAND_WRITTEN.replace("__eq__", "same"),
    ] {
        let assertion = "assert Version(5).bump(\"rc\") == Version(5, \"rc.1\")";
        assert_eq!(
            classify(&source, assertion)?,
            ExposureClass::Exposed,
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn an_argument_that_may_raise_or_is_compared_keeps_the_credit() -> Result<(), String> {
    let assertion = "assert Version(5).bump(\"rc\") == Version(5, \"rc.1\")";
    for old in [
        // `==` compares `patch`.
        "        return Version(self.patch + 1, token + \".2\")",
        // The new sum may raise, which the test does notice.
        "        return Version(self.patch, token + 1)",
        "        return Version(self.patch, render(token))",
        "        return make(self.patch, token + \".2\")",
    ] {
        assert_eq!(
            classify_edit(DATACLASS, old, assertion)?,
            ExposureClass::Exposed,
            "{old}"
        );
    }
    Ok(())
}
