#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A dunder owner whose test builds the instance through a method called on
//! the class (`Parts.parse("1.2.3")[1]`, #17859). The protocol syntax runs the
//! dunder on that instance, but nothing binds the syntax to it, so the test
//! relates as `dunder_protocol` and the finding abstains. Before, only a
//! file-name match related the test, and the finding read as a gap that told
//! the reader to add the direct call the test already makes.

use super::classify::classify_change_with_old;
use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::{apply_class_facts, related_test_candidates};
use super::{PythonOwner, PythonTest};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

type Check = Result<(), String>;

const PARTS: &str = "class Parts:\n    SEP = \".\"\n\n    def __init__(self, *items):\n        self.items = items\n\n    def __getitem__(self, index):\n        if index < 0:\n            raise IndexError(\"negative index\")\n        return self.items[index]\n\n    @classmethod\n    def parse(cls, text):\n        return cls(*[int(p) for p in text.split(\".\")])\n";

const PARTS_IMPORT: &str = "from parts import Parts\n\n\n";

fn owners() -> Vec<PythonOwner> {
    let mut owners = extract_owners(Path::new("parts.py"), PARTS);
    apply_class_facts(&mut owners);
    owners
}

fn owner<'a>(owners: &'a [PythonOwner], name: &str) -> Result<&'a PythonOwner, String> {
    owners
        .iter()
        .find(|owner| owner.name == name)
        .ok_or_else(|| format!("owner {name} must be extracted"))
}

fn one_test(src: &str) -> Result<Vec<PythonTest>, String> {
    let tests = extract_tests(Path::new("tests/test_parts.py"), src);
    if tests.len() == 1 {
        Ok(tests)
    } else {
        Err(format!(
            "fixture must parse exactly one test, got {}",
            tests.len()
        ))
    }
}

fn relation(name: &str, test_src: &str) -> Result<Option<&'static str>, String> {
    let owners = owners();
    let tests = one_test(test_src)?;
    Ok(related_test_candidates(owner(&owners, name)?, &tests)
        .first()
        .map(|candidate| candidate.relation.as_str()))
}

fn index_test(body: &str) -> String {
    format!("{PARTS_IMPORT}def test_index():\n{body}\n")
}

fn classify_getitem(test_src: &str) -> Result<Finding, String> {
    let owners = owners();
    let line = owner(&owners, "__getitem__")?.start_line + 1;
    let tests = one_test(test_src)?;
    classify_change_with_old(
        Path::new("parts.py"),
        line,
        "        if index < -1:",
        Some("        if index < 0:"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the change must yield a finding".to_string())
}

#[test]
fn given_an_instance_built_by_a_class_method_when_getitem_changes_then_the_finding_abstains()
-> Check {
    let test_src = index_test("    assert Parts.parse(\"1.2.3\")[1] == 2");
    assert_eq!(relation("__getitem__", &test_src)?, Some("dunder_protocol"));
    let finding = classify_getitem(&test_src)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("Static limit `dynamic_dispatch`")),
        "{:?}",
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("add a direct pytest or unittest call")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// #21980: a test that may not run does not change what the running one shows.
#[test]
fn given_a_skipped_test_beside_the_running_one_then_the_finding_still_abstains() -> Check {
    let owners = owners();
    let line = owner(&owners, "__getitem__")?.start_line + 1;
    for mark in ["skip(reason=\"off\")", "xfail"] {
        let source = format!(
            "import pytest\n\n{}\n\n@pytest.mark.{mark}\ndef test_other():\n    assert Parts.parse(\"1.2.3\")[2] == 3\n",
            index_test("    assert Parts.parse(\"1.2.3\")[1] == 2")
        );
        let tests = extract_tests(Path::new("tests/test_parts.py"), &source);
        assert_eq!(tests.len(), 2, "{mark}");
        let finding = classify_change_with_old(
            Path::new("parts.py"),
            line,
            "        if index < -1:",
            Some("        if index < 0:"),
            &owners,
            &tests,
        )
        .ok_or_else(|| "the change must yield a finding".to_string())?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{mark}");
    }
    Ok(())
}

#[test]
fn given_a_raises_block_over_a_class_method_built_local_then_the_finding_abstains() -> Check {
    let test_src = format!(
        "import pytest\n\n{PARTS_IMPORT}def test_negative_index_rejected():\n    version_info = Parts.parse(\"1.2.3\")\n    with pytest.raises(IndexError, match=\"negative index\"):\n        version_info[-1]\n"
    );
    assert_eq!(relation("__getitem__", &test_src)?, Some("dunder_protocol"));
    assert_eq!(
        classify_getitem(&test_src)?.class,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn given_an_alias_or_module_spelling_of_the_class_then_the_class_method_call_relates() -> Check {
    for test_src in [
        "from parts import Parts as P\n\n\ndef test_index():\n    assert P.parse(\"1.2.3\")[1] == 2\n",
        "import parts\n\n\ndef test_index():\n    assert parts.Parts.parse(\"1.2.3\")[1] == 2\n",
    ] {
        assert_eq!(
            relation("__getitem__", test_src)?,
            Some("dunder_protocol"),
            "{test_src}"
        );
    }
    Ok(())
}

#[test]
fn given_a_direct_construction_then_the_relation_is_unchanged() -> Check {
    let test_src = index_test("    assert Parts(1, 2, 3)[1] == 2");
    assert_eq!(relation("__getitem__", &test_src)?, Some("dunder_protocol"));
    Ok(())
}

#[test]
fn given_no_call_of_a_method_the_class_defines_then_the_name_heuristic_is_kept() -> Check {
    // Every row subscripts a value, so only the missing class-method call
    // keeps the test off the `dunder_protocol` relation.
    for body in [
        // A class attribute that is not a method builds no instance.
        "    assert Parts.SEP.join([\"1\", \"2\"])[0] == \"1\"",
        // A method the class body does not define.
        "    assert Parts.mro()[0] is Parts",
        // The method is named, not called.
        "    assert [Parts.parse][0] is not None\n    assert seen[0]",
        // The call is text in a string and in a comment.
        "    assert \"Parts.parse(1)\"[0] == \"P\"  # Parts.parse(1)\n    assert seen[0] is not Parts",
        // A method of the same name on another receiver.
        "    assert other.parse(\"1.2.3\")[1] == 2\n    assert Parts is not None",
    ] {
        assert_eq!(
            relation("__getitem__", &index_test(body))?,
            Some("same_stem"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn given_the_dunder_syntax_only_in_a_string_or_comment_then_the_heuristic_gap_is_kept() -> Check {
    let test_src = index_test(
        "    parts = Parts.parse(\"1.2.3\")  # parts[1]\n    assert parts.items != \"parts[1]\"",
    );
    assert_eq!(relation("__getitem__", &test_src)?, Some("same_stem"));
    assert_eq!(
        classify_getitem(&test_src)?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn given_a_class_name_that_is_not_the_owner_class_then_the_test_does_not_relate() -> Check {
    for test_src in [
        // A same-named class imported from another module.
        "from other import Parts\n\n\ndef test_index():\n    assert Parts.parse(\"1.2.3\")[1] == 2\n",
        // The imported name is rebound in the test body.
        "from parts import Parts\n\n\ndef test_index():\n    Parts = make_fake()\n    assert Parts.parse(\"1.2.3\")[1] == 2\n",
    ] {
        assert_eq!(relation("__getitem__", test_src)?, None, "{test_src}");
    }
    Ok(())
}

#[test]
fn given_the_class_is_named_but_the_called_method_is_on_another_class_then_the_heuristic_is_kept()
-> Check {
    for body in [
        // `Parts` is referenced, but the subscripted value comes from `Other`.
        "    value = Other.parse(\"1.2.3\")\n    assert isinstance(value, Parts)\n    assert value[1] == 2",
        // A member of another object that happens to be named like the class.
        "    assert other.Parts.parse(\"1.2.3\")[1] == 2\n    assert Parts is not None",
        // A longer name that ends with the class name.
        "    assert MyParts.parse(\"1.2.3\")[1] == 2\n    assert Parts is not None",
    ] {
        assert_eq!(
            relation("__getitem__", &index_test(body))?,
            Some("same_stem"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn given_a_class_method_call_without_the_dunder_syntax_then_the_heuristic_gap_is_kept() -> Check {
    // No subscript anywhere: `__getitem__` cannot run, so the gap stands.
    let test_src = index_test("    assert Parts.parse(\"1.2.3\").items == (1, 2, 3)");
    assert_eq!(relation("__getitem__", &test_src)?, Some("same_stem"));
    assert_eq!(
        classify_getitem(&test_src)?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn given_a_dunder_whose_syntax_is_not_modelled_then_the_class_method_call_alone_relates() -> Check {
    let src = "class Bag:\n    def __init__(self, items):\n        self.items = items\n\n    def __ior__(self, other):\n        self.items = self.items + other.items\n        return self\n\n    @classmethod\n    def of(cls, *items):\n        return cls(list(items))\n";
    let mut owners = extract_owners(Path::new("parts.py"), src);
    apply_class_facts(&mut owners);
    let tests = one_test(
        "from parts import Bag\n\n\ndef test_merge():\n    bag = Bag.of(1)\n    bag |= Bag.of(2)\n    assert bag.items == [1, 2]\n",
    )?;
    let relation = related_test_candidates(owner(&owners, "__ior__")?, &tests)
        .first()
        .map(|candidate| candidate.relation.as_str());
    assert_eq!(relation, Some("dunder_protocol"));
    Ok(())
}

#[test]
fn given_a_nested_owner_class_then_its_class_method_call_relates() -> Check {
    let src = "class Outer:\n    class Inner:\n        def __init__(self, items):\n            self.items = items\n\n        def __getitem__(self, index):\n            return self.items[index]\n\n        @classmethod\n        def parse(cls, text):\n            return cls(text.split(\".\"))\n";
    let mut owners = extract_owners(Path::new("parts.py"), src);
    apply_class_facts(&mut owners);
    let related = |body: &str| -> Result<Option<&'static str>, String> {
        let tests = one_test(&format!(
            "from parts import Outer\n\n\ndef test_index():\n{body}\n"
        ))?;
        Ok(
            related_test_candidates(owner(&owners, "__getitem__")?, &tests)
                .first()
                .map(|candidate| candidate.relation.as_str()),
        )
    };
    assert_eq!(
        related("    assert Outer.Inner.parse(\"1.2\")[1] == \"2\"")?,
        Some("dunder_protocol")
    );
    // The outer class has no `parse`; a call spelled on it is another method.
    assert_eq!(
        related("    assert Outer.parse(\"1.2\")[1] == \"2\"\n    assert Outer.Inner is not None")?,
        Some("same_stem")
    );
    Ok(())
}

#[test]
fn given_a_constructor_dunder_then_a_class_method_call_does_not_change_its_relation() -> Check {
    let test_src = index_test("    assert Parts.parse(\"1.2.3\")[1] == 2");
    assert_eq!(relation("__init__", &test_src)?, Some("same_stem"));
    Ok(())
}

#[test]
fn given_an_explicit_dunder_call_on_the_class_then_it_stays_a_syntactic_call() -> Check {
    let test_src = index_test("    assert Parts.__getitem__(Parts.parse(\"1.2.3\"), 1) == 2");
    assert_eq!(relation("__getitem__", &test_src)?, Some("syntactic_call"));
    Ok(())
}
