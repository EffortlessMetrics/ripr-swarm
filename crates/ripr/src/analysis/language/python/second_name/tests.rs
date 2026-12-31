#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::classify_change_with_old;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::apply_class_facts;
use super::uses;
use crate::domain::{ExposureClass, StageState};
use std::path::Path;

fn class_of(second: &str, test: &str) -> Result<(ExposureClass, StageState, usize), String> {
    let source = format!(
        "class Bag:\n    def __init__(self, items):\n        self.items = set(items)\n\n    def keep(self, other):\n        self.items = self.items & set(other)\n        return self\n{second}"
    );
    let file = Path::new("shapes/bag.py");
    let mut owners = extract_owners(file, &source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("tests/test_bag.py"),
        &format!(
            "from shapes.bag import Bag\n\n\ndef test_keep():\n    bag = Bag([1, 2])\n    {test}\n    assert bag.items == {{2}}\n"
        ),
    );
    let finding = classify_change_with_old(
        file,
        6,
        "        self.items = self.items & set(other)",
        Some("        self.items = self.items | set(other)"),
        &owners,
        &tests,
    )
    .ok_or_else(|| format!("{second}: the change must yield a finding"))?;
    Ok((
        finding.class,
        finding.ripr.reach.state,
        finding.related_tests.len(),
    ))
}

/// The operator, the call and the plain second name run the method: "cannot
/// tell", with no test related.
#[test]
fn a_method_used_under_its_second_name_is_not_called_unreached() -> Result<(), String> {
    for (second, test) in [
        ("\n    __iand__ = keep\n", "bag &= [2]"),
        ("\n    __and__ = __iand__ = keep\n", "bag = bag & [2]"),
        ("\n    __call__ = keep\n", "bag([2])"),
        ("\n    also = keep\n", "bag.also([2])"),
    ] {
        assert_eq!(
            class_of(second, test)?,
            (ExposureClass::StaticUnknown, StageState::Unknown, 0),
            "{second} {test}"
        );
    }
    // No second name, another method's, or one the test does not use.
    for (second, test) in [
        ("", "bag &= [2]"),
        ("\n    __iand__ = __init__\n", "bag &= [2]"),
        ("\n    __iand__ = keep\n", "bag.items = {2}"),
        ("\n    also = keep\n", "bag.items = {2}"),
    ] {
        assert_eq!(
            class_of(second, test)?.0,
            ExposureClass::NoStaticPath,
            "{second} {test}"
        );
    }
    // The method's own name keeps its credit.
    let (class, _, related) = class_of("\n    __iand__ = keep\n", "bag.keep([2])")?;
    assert_eq!((class, related), (ExposureClass::Exposed, 1));
    Ok(())
}

#[test]
fn a_dunder_is_used_through_its_own_operator() {
    for (body, name) in [
        ("bag &= other", "__iand__"),
        ("out = bag & other", "__and__"),
        ("out = 3 + bag", "__radd__"),
        ("assert a <= b", "__le__"),
        ("bag(3)", "__call__"),
        ("bag.also(3)", "also"),
        ("bag.__iand__(other)", "__iand__"),
        ("assert len(bag) == 1", "__len__"),
    ] {
        assert!(uses(body, name), "{body}: {name}");
    }
    for (body, name) in [
        ("out = bag & other", "__iand__"),
        ("out = bag | other", "__and__"),
        ("bag.also_not(3)", "also"),
        ("also(3)", "also"),
        ("assert bag.items == []", "__len__"),
    ] {
        assert!(!uses(body, name), "{body}: {name}");
    }
}
