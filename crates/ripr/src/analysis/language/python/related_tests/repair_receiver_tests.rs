//! Repair-start receivers that do not support `exposed` (#18811).
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::{PythonOwner, PythonTest};
use super::{
    PythonRelatedCandidate, PythonRelationKind, TestLookup, apply_class_facts,
    python_method_owner_has_no_bound_test, python_repair_placement_on,
    strong_test_calls_owner_method_on_bound_receiver, test_calls_method_on_bound_receiver,
};
use crate::domain::{ExposureClass, OracleKind, OracleStrength, RelatedTest, RelatedTestRole};
use std::path::Path;

const RULES: &str = "class Mixin:\n    pass\n\n\nclass Target:\n    def __init__(self, base=0):\n        self.base = base\n\n    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    @classmethod\n    def make_rival(cls, base):\n        return Rival()\n\n    @classmethod\n    def make_maybe(cls, base):\n        if base:\n            return cls(base)\n        return Rival()\n\n    @classmethod\n    def make_falls_off(cls, base):\n        if base:\n            return cls(base)\n\n    @staticmethod\n    def build(base):\n        return Target(base)\n\n    def total(self, n):\n        return n + 1 + self.base\n\n\nclass Rival:\n    def total(self, n):\n        return n + 5\n\n\nclass Other:\n    @classmethod\n    def make(cls, base):\n        return cls()\n\n    def total(self, n):\n        return n + 7\n\n\ndef make_target():\n    return Target()\n";

const HEAD: &str = "from rules import Mixin, Other, Rival, Target, make_target\n\n\n";

struct Outcome {
    /// `python_repair_placement_on` kept a runnable repair for the test.
    repair: bool,
    /// The classification-layer receiver evidence reads the test as bound.
    classification: bool,
}

fn owners() -> Result<Vec<PythonOwner>, String> {
    let mut owners = extract_owners(Path::new("rules.py"), RULES);
    apply_class_facts(&mut owners);
    Ok(owners)
}

fn outcome(test_source: &str) -> Result<Outcome, String> {
    outcome_after(test_source, |_| {})
}

/// `outcome` for a test whose workspace-pass facts `adjust` sets first.
fn outcome_after(test_source: &str, adjust: impl Fn(&mut PythonTest)) -> Result<Outcome, String> {
    outcome_with(HEAD, test_source, adjust)
}

/// `outcome_after` for a test module that opens with `head` instead of [`HEAD`].
fn outcome_with(
    head: &str,
    test_source: &str,
    adjust: impl Fn(&mut PythonTest),
) -> Result<Outcome, String> {
    let owners = owners()?;
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("missing Target.total")?;
    let mut tests = extract_tests(
        Path::new("tests/test_rules.py"),
        &format!("{head}{test_source}"),
    );
    tests.iter_mut().for_each(&adjust);
    let [test] = tests.as_slice() else {
        return Err(format!("expected one test, parsed {}", tests.len()));
    };
    assert_eq!(test.name, "test_it");
    assert!(
        test.body_text.contains("total("),
        "the parsed test must contain the method call: {:?}",
        test.body_text
    );
    let candidates = [PythonRelatedCandidate {
        test,
        relation: PythonRelationKind::SyntacticCall,
        forwarder: None,
    }];
    let repair = python_repair_placement_on(
        &ExposureClass::WeaklyExposed,
        &candidates,
        Some(owner),
        false,
    )
    .is_some();
    Ok(Outcome {
        repair,
        classification: classification_reads_bound(owner, &tests)?,
    })
}

fn classification_reads_bound(owner: &PythonOwner, tests: &[PythonTest]) -> Result<bool, String> {
    let test = tests.first().ok_or("missing test")?;
    let related = RelatedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        line: test.line,
        oracle: Some("assert t.total(1) == 2".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    };
    let class = "Target".to_string();
    let method = "total".to_string();
    let lookup = TestLookup::new(tests);
    Ok(strong_test_calls_owner_method_on_bound_receiver(
        owner,
        Some(&class),
        Some(&method),
        &[&related],
        &lookup,
    ))
}

/// Every shape here gets a repair start and never supports classification.
fn assert_repair_only(shapes: &[(&str, &str)]) -> Result<(), String> {
    for (label, source) in shapes {
        let outcome = outcome(source)?;
        assert!(outcome.repair, "{label}: a repair should start");
        assert!(
            !outcome.classification,
            "{label}: classification evidence must stay narrow"
        );
    }
    Ok(())
}

fn assert_no_card(shapes: &[(&str, &str)]) -> Result<(), String> {
    for (label, source) in shapes {
        let outcome = outcome(source)?;
        assert!(!outcome.repair, "{label}: no repair card");
        assert!(
            !outcome.classification,
            "{label}: not bound for classification"
        );
    }
    Ok(())
}

#[test]
fn the_narrow_shapes_keep_both_repair_and_classification() -> Result<(), String> {
    for source in [
        "def test_it():\n    t = Target()\n    assert t.total(1)\n",
        "def test_it():\n    assert Target().total(1)\n",
    ] {
        let outcome = outcome(source)?;
        assert!(outcome.repair && outcome.classification, "{source}");
    }
    Ok(())
}

#[test]
fn an_annotated_local_starts_a_repair_without_supporting_exposure() -> Result<(), String> {
    assert_repair_only(&[
        (
            "annotated factory result",
            "def test_it():\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
        (
            "annotated with indentation and spacing",
            "def test_it():\n    t : Target=make_target()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn an_annotated_local_that_is_not_a_single_declaration_of_the_class_gets_no_card()
-> Result<(), String> {
    assert_no_card(&[
        (
            "annotated twice",
            "def test_it():\n    t: Target = make_target()\n    t: Target = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated then assigned",
            "def test_it():\n    t: Target = make_target()\n    t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotation without a value",
            "def test_it():\n    t: Target\n    t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotation names another class",
            "def test_it():\n    t: Rival = make_target()\n    assert t.total(1)\n",
        ),
        (
            "annotation name rebound in the test",
            "def test_it():\n    Target = Rival\n    t: Target = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a loop",
            "def test_it():\n    t: Target = make_target()\n    for t in [Rival()]:\n        assert t.total(1)\n",
        ),
        (
            "annotated local is a parameter",
            "def test_it(t):\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
        (
            "annotation on another receiver",
            "def test_it():\n    t: Target = make_target()\n    u = Rival()\n    assert u.total(1)\n",
        ),
    ])
}

#[test]
fn a_module_global_bound_once_starts_a_repair_without_supporting_exposure() -> Result<(), String> {
    assert_repair_only(&[
        (
            "global built from the class",
            "SUBJECT = Target()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "annotated global built from the class",
            "SUBJECT: Target = Target(1)\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global built by a constructor classmethod",
            "SUBJECT = Target.make(1)\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
    ])
}

#[test]
fn a_module_global_that_may_hold_another_object_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "global bound twice",
            "SUBJECT = Target()\nSUBJECT = Rival()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global shadowed by a local",
            "SUBJECT = Target()\n\n\ndef test_it():\n    SUBJECT = Rival()\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global shadowed by a parameter",
            "SUBJECT = Target()\n\n\ndef test_it(SUBJECT):\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global rewritten through a global statement",
            "SUBJECT = Target()\n\n\ndef test_it():\n    global SUBJECT\n    SUBJECT = Rival()\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global built from another class",
            "SUBJECT = Rival()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global built by an unannotated factory",
            "SUBJECT = make_target()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "global built by a classmethod that may return another class",
            "SUBJECT = Target.make_maybe(1)\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "class rebound after the global",
            "SUBJECT = Target()\nTarget = Rival\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
    ])
}

#[test]
fn a_subclass_that_inherits_the_method_starts_a_repair_without_supporting_exposure()
-> Result<(), String> {
    assert_repair_only(&[
        (
            "bound subclass instance",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "inline subclass instance",
            "class Sub(Target):\n    def other(self):\n        return 1\n\n\ndef test_it():\n    assert Sub().total(1)\n",
        ),
        (
            "annotated subclass instance",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t: Sub = make_target()\n    assert t.total(1)\n",
        ),
        (
            "subclass global",
            "class Sub(Target):\n    pass\n\n\nSUBJECT = Sub()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
    ])
}

#[test]
fn a_subclass_that_may_change_the_method_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "subclass overrides the method",
            "class Sub(Target):\n    def total(self, n):\n        return 0\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass assigns the method name",
            "class Sub(Target):\n    total = None\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass of another class",
            "class Sub(Rival):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass with a mixin ahead of the class",
            "class Sub(Mixin, Target):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass with a metaclass keyword",
            "class Sub(Target, metaclass=type):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass that rewrites attribute lookup",
            "class Sub(Target):\n    def __getattribute__(self, name):\n        return None\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass defined twice",
            "class Sub(Target):\n    pass\n\n\nclass Sub(Rival):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass name rebound in the test",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    Sub = Rival\n    t = Sub()\n    assert t.total(1)\n",
        ),
        (
            "subclass instance bound twice",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    t = Rival()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn a_constructor_classmethod_starts_a_repair_without_supporting_exposure() -> Result<(), String> {
    assert_repair_only(&[
        (
            "bound classmethod result",
            "def test_it():\n    t = Target.make(1)\n    assert t.total(1)\n",
        ),
        (
            "inline classmethod result",
            "def test_it():\n    assert Target.make(1).total(1)\n",
        ),
    ])
}

#[test]
fn a_classmethod_that_may_return_something_else_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "classmethod returns another class",
            "def test_it():\n    t = Target.make_rival(1)\n    assert t.total(1)\n",
        ),
        (
            "classmethod returns another class on one path",
            "def test_it():\n    t = Target.make_maybe(1)\n    assert t.total(1)\n",
        ),
        (
            "classmethod can fall off its end",
            "def test_it():\n    t = Target.make_falls_off(1)\n    assert t.total(1)\n",
        ),
        (
            "staticmethod constructor",
            "def test_it():\n    t = Target.build(1)\n    assert t.total(1)\n",
        ),
        (
            "classmethod of a different class",
            "def test_it():\n    t = Other.make(1)\n    assert t.total(1)\n",
        ),
        (
            "classmethod result rebound",
            "def test_it():\n    t = Target.make(1)\n    t = Rival()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn unreadable_receivers_and_foreign_classes_keep_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "foreign class",
            "def test_it():\n    assert Rival().total(1)\n",
        ),
        (
            "unannotated factory",
            "def test_it():\n    t = make_target()\n    assert t.total(1)\n",
        ),
        (
            "loop over instances",
            "def test_it():\n    for t in [Target(), Target(1)]:\n        assert t.total(1)\n",
        ),
    ])
}

#[test]
fn only_a_sole_cls_returning_classmethod_is_recorded_as_a_constructor() -> Result<(), String> {
    let owners = owners()?;
    let total = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("missing Target.total")?;
    assert_eq!(
        total.class_facts.total_instance_factories.as_slice(),
        ["make".to_string()]
    );
    let other = owners
        .iter()
        .find(|owner| owner.qualified_name == "Other.make")
        .ok_or("missing Other.make")?;
    assert_eq!(
        other.class_facts.total_instance_factories.as_slice(),
        ["make".to_string()]
    );
    assert!(
        owners
            .iter()
            .find(|owner| owner.qualified_name == "Rival.total")
            .ok_or("missing Rival.total")?
            .class_facts
            .total_instance_factories
            .is_empty()
    );
    Ok(())
}

#[test]
fn a_patched_method_or_constructor_attribute_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "subclass method patched in the test",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    Sub.total = lambda self, n: 0\n    assert Sub().total(1)\n",
        ),
        (
            "subclass method patched at module scope",
            "class Sub(Target):\n    pass\n\n\nSub.total = lambda self, n: 0\n\n\ndef test_it():\n    assert Sub().total(1)\n",
        ),
        (
            "annotated receiver with the method patched",
            "def test_it():\n    Target.total = lambda self, n: 0\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
        (
            "global receiver with the method patched",
            "SUBJECT = Target()\nTarget.total = lambda self, n: 0\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "classmethod replaced in the test",
            "def test_it():\n    Target.make = classmethod(lambda cls, base: Rival())\n    t = Target.make(1)\n    assert t.total(1)\n",
        ),
        (
            "inline classmethod replaced in the test",
            "def test_it():\n    Target.make = classmethod(lambda cls, base: Rival())\n    assert Target.make(1).total(1)\n",
        ),
        (
            "method patched through setattr",
            "def test_it(monkeypatch):\n    monkeypatch.setattr(Target, 'total', lambda self, n: 0)\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn a_receiver_rebound_by_a_target_form_assignment_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "annotated local rebound by tuple unpacking",
            "def test_it():\n    t: Target = make_target()\n    t, u = Rival(), 1\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a list target",
            "def test_it():\n    t: Target = make_target()\n    [t] = [Rival()]\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a one-line if",
            "def test_it(x):\n    t: Target = make_target()\n    if x: t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound in an else clause",
            "def test_it(flag):\n    t: Target = make_target()\n    if flag:\n        pass\n    else: t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a chained assignment",
            "def test_it():\n    t: Target = make_target()\n    u = t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "constructed local rebound by tuple unpacking",
            "def test_it():\n    t = Target.make(1)\n    t, u = Rival(), 1\n    assert t.total(1)\n",
        ),
        (
            "constructed local rebound by a one-line if",
            "def test_it(x):\n    t = Target.make(1)\n    if x: t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "subclass local rebound by a list target",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t = Sub()\n    [t] = [Rival()]\n    assert t.total(1)\n",
        ),
        (
            "module global shadowed by a tuple target",
            "SUBJECT = Target()\n\n\ndef test_it():\n    SUBJECT, u = Rival(), 1\n    assert SUBJECT.total(1)\n",
        ),
        (
            "subclass name rebound by a one-line if",
            "class Sub(Target):\n    pass\n\n\ndef test_it(x):\n    if x: Sub = Rival\n    t = Sub()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn comparisons_keywords_and_strings_do_not_read_as_rebinding() -> Result<(), String> {
    assert_repair_only(&[(
        "no target-form write of the receiver",
        "def test_it():\n    t: Target = make_target()\n    assert t.total(n=1) == 2\n    assert t != 3 and t <= 4\n    note = 't = 1'  # t = 2\n    assert t.total(1)\n",
    )])
}

#[test]
fn an_annotation_over_another_class_construction_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "annotated with a rival construction",
            "def test_it():\n    t: Target = Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated with a module-qualified rival construction",
            "def test_it():\n    t: Target = rules.Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated with a rival construction in a conditional",
            "def test_it(x):\n    t: Target = Target() if x else Rival()\n    assert t.total(1)\n",
        ),
        (
            "annotated with a classmethod of another class",
            "def test_it():\n    t: Target = Other.make(1)\n    assert t.total(1)\n",
        ),
    ])?;
    assert_repair_only(&[
        (
            "annotated with the class itself",
            "def test_it():\n    t: Target = Target()\n    assert t.total(1)\n",
        ),
        (
            "annotated with a constructor classmethod",
            "def test_it():\n    t: Target = Target.make(1)\n    assert t.total(1)\n",
        ),
        (
            "annotated with a factory",
            "def test_it():\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
    ])
}

#[test]
fn a_declaration_in_a_nested_scope_or_string_is_not_read() -> Result<(), String> {
    assert_no_card(&[
        (
            "declaration inside a nested function",
            "def test_it():\n    def inner():\n        t: Target = make_target()\n    t = Rival()\n    assert t.total(1)\n",
        ),
        (
            "declaration inside a triple-quoted string",
            "def test_it():\n    doc = \"\"\"\n    t: Target = make_target()\n    \"\"\"\n    t = Rival()\n    assert t.total(1)\n",
        ),
    ])
}

/// The module rebinding control of #18806: a class name the test module
/// binds again reads no card through the narrow or the widened shapes.
#[test]
fn a_class_name_the_module_rebinds_gets_no_card_through_any_shape() -> Result<(), String> {
    assert_no_card(&[
        (
            "rebound class, local construction",
            "Target = Rival\n\n\ndef test_it():\n    t = Target()\n    assert t.total(1)\n",
        ),
        (
            "rebound class, classmethod constructor",
            "Target = Rival\n\n\ndef test_it():\n    t = Target.make(1)\n    assert t.total(1)\n",
        ),
        (
            "rebound class, inline classmethod constructor",
            "Target = Rival\n\n\ndef test_it():\n    assert Target.make(1).total(1)\n",
        ),
        (
            "rebound class, annotated local",
            "Target = Rival\n\n\ndef test_it():\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
    ])
}

/// Review of the final #18811 head: a double-underscore attribute write at
/// module scope can change which function any call on the class runs, so the
/// widened shapes decline. Control: the same modules without the write start
/// a repair (pinned by the positive tests above).
#[test]
fn a_module_level_dunder_write_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "subclass attribute lookup replaced at module scope",
            "class Sub(Target):\n    pass\n\n\nSub.__getattribute__ = lambda self, name: (lambda *args: 0)\n\n\ndef test_it():\n    assert Sub().total(1)\n",
        ),
        (
            "global instance given another class",
            "SUBJECT = Target()\nSUBJECT.__class__ = Rival\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n",
        ),
        (
            "annotated receiver with construction replaced",
            "Target.__new__ = lambda cls, *args: Rival()\n\n\ndef test_it():\n    t: Target = make_target()\n    assert t.total(1)\n",
        ),
    ])
}

/// A statement head that binds several names without `=` rebinds the
/// receiver too.
#[test]
fn a_receiver_rebound_in_a_multi_name_statement_head_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "annotated local rebound by a tuple loop target",
            "def test_it():\n    t: Target = make_target()\n    for _, t in [(0, Rival())]:\n        assert t.total(1)\n",
        ),
        (
            "classmethod-built local rebound by a tuple loop target",
            "def test_it():\n    t = Target.make(1)\n    for _, t in [(0, Rival())]:\n        assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a tuple with target",
            "def test_it():\n    t: Target = make_target()\n    with pair() as (first, t):\n        assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a multi-name import",
            "def test_it():\n    t: Target = make_target()\n    from rivals import first, t\n    assert t.total(1)\n",
        ),
        (
            "annotated local rebound by a match capture",
            "def test_it():\n    item: Target = make_target()\n    match Rival():\n        case item:\n            assert item.total(1)\n",
        ),
        (
            "classmethod-built local read through a comprehension tuple target",
            "def test_it():\n    t = Target.make(1)\n    assert all(t.total(1) for _, t in [(0, Rival())])\n",
        ),
        (
            "annotated local rebound by an import list on later lines",
            "def test_it():\n    t: Target = make_target()\n    from rivals import (\n        first,\n        t,\n    )\n    assert t.total(1)\n",
        ),
        (
            "global instance shadowed by a tuple loop target",
            "SUBJECT = Target()\n\n\ndef test_it():\n    for _, SUBJECT in [(0, Rival())]:\n        assert SUBJECT.total(1)\n",
        ),
    ])
}

/// The bound local must hold the constructed instance itself: text after the
/// call's closing bracket binds something else.
#[test]
fn a_construction_that_is_not_the_whole_right_hand_side_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "classmethod construction in a conditional",
            "def test_it(flag):\n    t = Target.make(1) if flag else Rival()\n    assert t.total(1)\n",
        ),
        (
            "subclass construction or another object",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t = Sub() or Rival()\n    assert t.total(1)\n",
        ),
        (
            "attribute of a subclass instance",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    t = Sub().child\n    assert t.total(1)\n",
        ),
        (
            "method result of a classmethod-built instance",
            "def test_it():\n    t = Target.make(1).wrapper()\n    assert t.total(1)\n",
        ),
    ])?;
    // Controls: the whole right-hand side, with a string argument holding a
    // bracket and a trailing comment, still starts a repair.
    assert_repair_only(&[
        (
            "classmethod construction with a string argument",
            "def test_it():\n    t = Target.make(\"a)\")\n    assert t.total(1)\n",
        ),
        (
            "classmethod construction with a trailing comment",
            "def test_it():\n    t = Target.make(1)  # built\n    assert t.total(1)\n",
        ),
    ])
}

/// An annotation is taken as declared only when the first line shows the
/// whole value and its callee is not spelled like a test double.
#[test]
fn an_annotation_over_a_test_double_or_an_open_value_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "annotated autospec",
            "def test_it(mocker):\n    t: Target = mocker.create_autospec(Target)\n    assert t.total(1)\n",
        ),
        (
            "annotated fake factory",
            "def test_it():\n    t: Target = make_fake_target()\n    assert t.total(1)\n",
        ),
        (
            "annotated value with an operand on the next line",
            "def test_it(flag):\n    t: Target = (flag and\n        Rival())\n    assert t.total(1)\n",
        ),
        (
            "annotated value continued on the next line",
            "def test_it():\n    t: Target = (\n        Rival()\n    )\n    assert t.total(1)\n",
        ),
    ])?;
    // Controls: a word that only contains a double's spelling, an unrelated
    // loop, import and `as` clause, and a docstring saying "as" keep the card.
    assert_repair_only(&[
        (
            "annotated value from a dispatch helper",
            "def test_it():\n    t: Target = dispatch_target()\n    assert t.total(1)\n",
        ),
        (
            "annotated local beside unrelated binders",
            "def test_it():\n    \"\"\"Behaves as the target does.\"\"\"\n    import os\n    t: Target = make_target()\n    for index, other in enumerate([1]):\n        pass\n    with open(os.devnull) as handle:\n        assert t.total(1)\n",
        ),
    ])
}

/// Another file that writes the test module's global or subclass
/// (`test_rules.SUBJECT = Rival()` in a conftest), or a fixture that
/// substitutes the owner, is outside the test's text: the workspace pass
/// records it and the widened shapes decline. Control: the same sources with
/// no such record start a repair.
#[test]
fn a_foreign_write_or_fixture_substitution_gets_no_card() -> Result<(), String> {
    let global = "SUBJECT = Target()\n\n\ndef test_it():\n    assert SUBJECT.total(1)\n";
    let subclass = "class Sub(Target):\n    pass\n\n\ndef test_it():\n    assert Sub().total(1)\n";
    let annotated = "def test_it():\n    t: Target = make_target()\n    assert t.total(1)\n";
    for (label, source) in [
        ("global", global),
        ("subclass", subclass),
        ("annotated", annotated),
    ] {
        assert!(
            outcome(source)?.repair,
            "control {label}: a repair should start"
        );
    }
    let foreign = |name: &'static str| {
        move |test: &mut PythonTest| {
            test.constant_rebinding.foreign_attributes =
                std::sync::Arc::new(vec![name.to_string()]);
        }
    };
    for (label, source, name) in [
        ("foreign write of the global", global, "SUBJECT"),
        ("foreign write of the subclass", subclass, "Sub"),
        ("foreign write of the class name", annotated, "Target"),
        ("foreign dynamic write", global, "*"),
    ] {
        let outcome = outcome_after(source, foreign(name))?;
        assert!(!outcome.repair, "{label}: no repair card");
        assert!(
            !outcome.classification,
            "{label}: not bound for classification"
        );
    }
    for (label, source) in [
        ("global", global),
        ("subclass", subclass),
        ("annotated", annotated),
    ] {
        let outcome = outcome_after(source, |test| {
            test.constant_rebinding.fixture_substitution = true;
        })?;
        assert!(
            !outcome.repair,
            "fixture substitution, {label}: no repair card"
        );
    }
    Ok(())
}

/// Which classes of `source` record a `make` classmethod as a total instance
/// factory (#18811), read from each class's `total` method owner.
fn total_factories_by_class(source: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut owners = extract_owners(Path::new("rules.py"), source);
    apply_class_facts(&mut owners);
    Ok(owners
        .iter()
        .filter(|owner| owner.name == "total")
        .map(|owner| {
            (
                owner.class_path.clone(),
                owner.class_facts.total_instance_factories.to_vec(),
            )
        })
        .collect())
}

/// `constructs_own_class_on_every_path` is read only by the repair-placement
/// receiver: a classmethod is a total factory only when it is the one plain
/// `@classmethod` definition, its body ends in a top-level `return`, and every
/// return is `cls(...)`. Every other shape is rejected, including the
/// conservative ones a human would accept (`if`/`else` both returning).
#[test]
fn a_classmethod_is_a_total_factory_only_on_the_plain_trailing_return_shape() -> Result<(), String>
{
    let classes = [
        (
            "Plain",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n",
        ),
        (
            "IfElse",
            "    @classmethod\n    def make(cls, base):\n        if base:\n            return cls(base)\n        else:\n            return cls(0)\n",
        ),
        (
            "Raises",
            "    @classmethod\n    def make(cls, base):\n        if base:\n            return cls(base)\n        raise ValueError(base)\n",
        ),
        (
            "NestedDef",
            "    @classmethod\n    def make(cls, base):\n        if base:\n            return cls(base)\n\n        def helper():\n            return cls(0)\n",
        ),
        (
            "Asynchronous",
            "    @classmethod\n    async def make(cls, base):\n        return cls(base)\n",
        ),
        (
            "Yields",
            "    @classmethod\n    def make(cls, base):\n        yield cls(base)\n        return cls(base)\n",
        ),
        (
            "Decorated",
            "    @classmethod\n    @wrapper\n    def make(cls, base):\n        return cls(base)\n",
        ),
        (
            "Duplicate",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    @classmethod\n    def make(cls, base):\n        return cls(base)\n",
        ),
        (
            "Rebound",
            "    @classmethod\n    def make(cls, base):\n        cls = Plain\n        return cls(base)\n",
        ),
        (
            "Reassigned",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    make = Rival\n",
        ),
        (
            "Annotated",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    make: object = None\n",
        ),
        (
            "Deleted",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    del make\n",
        ),
        (
            "Imported",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    from rivals import make\n",
        ),
        (
            "Walrus",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    (make := Rival)\n",
        ),
        (
            "WalrusIf",
            "    @classmethod\n    def make(cls, base):\n        return cls(base)\n\n    if (make := Rival):\n        pass\n",
        ),
    ];
    let source: String = classes
        .iter()
        .map(|(name, make)| {
            format!("class {name}:\n{make}\n    def total(self, n):\n        return n\n\n\n")
        })
        .collect();
    let factories = total_factories_by_class(&source)?;
    assert_eq!(factories.len(), classes.len(), "{factories:?}");
    for (class, made) in &factories {
        if class == "Plain" {
            assert_eq!(made.as_slice(), ["make".to_string()], "control: {class}");
        } else {
            assert!(
                made.is_empty(),
                "{class} must not be a total factory: {made:?}"
            );
        }
    }
    Ok(())
}

/// The `module_rebinds` guard of `test_calls_method_on_bound_receiver` is not
/// dead: a module-qualified class local (`rules.Target`) is built from an
/// `import rules` that `owner_class_locals` does not itself check against a
/// module-level `rules = other`. The same test with the import untouched is
/// bound.
#[test]
fn a_rebound_module_qualifier_is_not_a_bound_receiver() -> Result<(), String> {
    let owners = owners()?;
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Target.total")
        .ok_or("missing Target.total")?;
    let body = "def test_it():\n    assert rules.Target().total(1)\n";
    let bound = |prefix: &str| -> Result<(bool, bool), String> {
        let tests = extract_tests(Path::new("tests/test_rules.py"), &format!("{prefix}{body}"));
        let [test] = tests.as_slice() else {
            return Err(format!("expected one test, parsed {}", tests.len()));
        };
        Ok((
            !super::owner_class_locals(test, owner, "Target").is_empty(),
            test_calls_method_on_bound_receiver(test, owner, "Target", "total"),
        ))
    };
    assert_eq!(bound("import rules\n\n\n")?, (true, true), "control");
    assert_eq!(
        bound("import rules\nrules = other\n\n\n")?,
        (true, false),
        "the class local survives `owner_class_locals`; only the guard refuses"
    );
    // An unused rebound qualifier drops only its own spelling (#19006 review).
    let tests = extract_tests(
        Path::new("tests/test_rules.py"),
        "from rules import Target\nimport rules\nrules = None\n\n\ndef test_it():\n    assert Target().total(1)\n",
    );
    let [test] = tests.as_slice() else {
        return Err("expected one test".to_string());
    };
    let locals = super::owner_class_locals(test, owner, "Target");
    assert!(
        locals.iter().any(|local| local == "rules.Target"),
        "{locals:?}"
    );
    assert!(test_calls_method_on_bound_receiver(
        test, owner, "Target", "total"
    ));
    Ok(())
}

/// #19006 review: a module-scope `Target` from another module is not the owner
/// because the test body imports the owner's `Target` itself.
#[test]
fn a_module_scope_class_the_test_body_imports_again_gets_no_card() -> Result<(), String> {
    let head = "from rivals import Target, Rival\n\n\n";
    for (label, source) in [
        (
            "global",
            "SUBJECT = Target()\n\n\ndef test_it():\n    from rules import Target\n    assert SUBJECT.total(1)\n",
        ),
        (
            "subclass",
            "class Sub(Target):\n    pass\n\n\ndef test_it():\n    from rules import Target\n    assert Sub().total(1)\n",
        ),
    ] {
        let outcome = outcome_with(head, source, |_| {})?;
        assert!(!outcome.repair && !outcome.classification, "{label}");
    }
    Ok(())
}

/// #19006 review: a parameter of a nested `def` or `lambda` that is spelled
/// like the receiver runs the call on its own argument.
#[test]
fn a_receiver_name_a_nested_function_takes_as_a_parameter_gets_no_card() -> Result<(), String> {
    assert_no_card(&[
        (
            "annotated",
            "def test_it():\n    item: Target = make_target()\n\n    def check(item):\n        return item.total(1)\n\n    assert check(Rival()) > 0\n",
        ),
        (
            "bound local",
            "def test_it():\n    subject = Target()\n\n    def check(subject):\n        return subject.total(1)\n\n    assert check(Rival()) > 0\n",
        ),
        (
            "lambda",
            "def test_it():\n    subject = Target()\n    check = lambda subject: subject.total(1)\n    assert check(Rival()) > 0\n",
        ),
        (
            "paren in a string default",
            "def test_it():\n    item: Target = make_target()\n\n    def check(sep=\")\", item=None):\n        return item.total(1)\n\n    assert check(item=Rival()) > 0\n",
        ),
        (
            "paren in a signature comment",
            "def test_it():\n    item: Target = make_target()\n\n    def check(\n        sep,  # done)\n        item,\n    ):\n        return item.total(1)\n\n    assert check(item=Rival()) > 0\n",
        ),
        (
            "lambda default holding a colon",
            "def test_it():\n    item: Target = make_target()\n    check = lambda *, key=data[1:2], item: item.total(1)\n    assert check(item=Rival()) > 0\n",
        ),
        (
            "module global",
            "SUBJECT = Target()\n\n\ndef test_it():\n    def check(SUBJECT):\n        return SUBJECT.total(1)\n\n    assert check(Rival()) > 0\n",
        ),
    ])?;
    let outcome = outcome(
        "def test_it():\n    subject = Target()\n\n    def helper(other):\n        return other\n\n    assert helper(subject.total(1))\n",
    )?;
    assert!(outcome.repair && outcome.classification, "control");
    assert_repair_only(&[(
        "annotated beside an unrelated nested parameter",
        "def test_it():\n    item: Target = make_target()\n\n    def helper(other):\n        return other\n\n    assert helper(item.total(1))\n",
    )])
}

/// #19006 review: the rival construction is read by call syntax, not by the
/// text of a string argument.
#[test]
fn an_annotation_value_is_read_by_call_syntax() -> Result<(), String> {
    assert_no_card(&[
        (
            "spaced rival construction",
            "def test_it():\n    item: Target = Rival ()\n    assert item.total(1)\n",
        ),
        (
            "rival construction after a string",
            "def test_it():\n    item: Target = pick(\"a\", Rival())\n    assert item.total(1)\n",
        ),
        (
            "triple-quoted value",
            "def test_it():\n    item: Target = pick(\"\"\"x\"\"\")\n    assert item.total(1)\n",
        ),
        (
            "subscripted rival construction",
            "def test_it():\n    item: Target = Rival[int]()\n    assert item.total(1)\n",
        ),
        (
            "f-string field",
            "def test_it():\n    item: Target = make_target(f\"{Rival()}\")\n    assert item.total(1)\n",
        ),
        (
            "raw f-string field",
            "def test_it():\n    item: Target = make_target(Rf\"{Rival()}\")\n    assert item.total(1)\n",
        ),
    ])?;
    assert_repair_only(&[
        (
            "class name inside a string argument",
            "def test_it():\n    item: Target = make_target(\"Rival()\")\n    assert item.total(1)\n",
        ),
        (
            "spaced own construction",
            "def test_it():\n    item: Target = Target ()\n    assert item.total(1)\n",
        ),
    ])
}

/// #19006 review: `Target[int]()` is a construction of `Target`.
#[test]
fn a_direct_generic_construction_starts_a_repair_only_for_the_owner_class() -> Result<(), String> {
    assert_repair_only(&[
        (
            "inline",
            "def test_it():\n    assert Target[int]().total(1)\n",
        ),
        (
            "bound",
            "def test_it():\n    item = Target[dict[str, int]](1)\n    assert item.total(1)\n",
        ),
    ])?;
    assert_no_card(&[
        (
            "foreign inline",
            "def test_it():\n    assert Rival[int]().total(1)\n",
        ),
        (
            "call inside the subscript",
            "def test_it():\n    assert Target[Rival()]().total(1)\n",
        ),
        (
            "not called",
            "def test_it():\n    assert Target[int].total(1)\n",
        ),
    ])
}

/// #19943: the "no related test is bound to the changed class" wording
/// follows the placement filter. It holds only for a method owner with a
/// related test, none of which the filter accepts.
#[test]
fn the_unbound_wording_holds_only_when_no_related_test_runs_the_method_owner() -> Result<(), String>
{
    let owners = owners()?;
    let owner_named = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.qualified_name == name)
            .ok_or_else(|| format!("missing {name}"))
    };
    let method = owner_named("Target.total")?;
    let function = owner_named("make_target")?;
    let unbound = |owner: &PythonOwner, test_source: &str| -> Result<bool, String> {
        let tests = extract_tests(
            Path::new("tests/test_rules.py"),
            &format!("{HEAD}{test_source}"),
        );
        assert!(!tests.is_empty(), "no test parsed from {test_source:?}");
        let candidates: Vec<_> = tests
            .iter()
            .map(|test| PythonRelatedCandidate {
                test,
                relation: PythonRelationKind::SyntacticCall,
                forwarder: None,
            })
            .collect();
        let placed = python_repair_placement_on(
            &ExposureClass::WeaklyExposed,
            &candidates,
            Some(owner),
            false,
        )
        .is_some();
        let unbound = python_method_owner_has_no_bound_test(owner, &candidates);
        assert!(
            !(placed && unbound),
            "a placed repair and the unbound wording contradict each other: {test_source:?}"
        );
        Ok(unbound)
    };
    let bound = "def test_it():\n    assert Target().total(1)\n";
    let foreign = "def test_it():\n    assert Rival().total(1)\n";
    let opaque = "def test_it(thing):\n    assert thing.total(1)\n";
    assert!(!unbound(method, bound)?);
    assert!(unbound(method, foreign)?);
    assert!(unbound(method, opaque)?);
    // One bound test among unbound ones is enough to name a test.
    let mixed = format!("{foreign}\n\ndef test_own():\n    assert Target().total(1)\n");
    assert!(!unbound(method, &mixed)?);
    // A function owner has no class to bind, and a method owner with no
    // related test has no test the old wording could point at.
    assert!(!unbound(
        function,
        "def test_it():\n    assert make_target()\n"
    )?);
    assert!(!python_method_owner_has_no_bound_test(method, &[]));
    Ok(())
}
