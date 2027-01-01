#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::classify::classify_change_with_old;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::apply_class_facts;
use super::{hands_over, mark_calls_on_values};
use crate::domain::{ExposureClass, StageState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const FIRST: &str = "class First:\n    def agg(self, value):\n        return value + 1\n\n\nclass Other:\n    def agg(self, value):\n        return value\n\n\n";
const RUN: &str = "def run(spec, value):\n    return spec.agg(value)\n";

fn class_of(rest: &str, body: &str) -> Result<(ExposureClass, StageState, usize), String> {
    let source = format!("{FIRST}{rest}");
    let (file, test_file) = (Path::new("shapes/agg.py"), Path::new("tests/test_agg.py"));
    let test =
        format!("from shapes.agg import First, Other, Runner, run\n\n\ndef test_agg():\n{body}");
    let mut owners = extract_owners(file, &source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(test_file, &test);
    let sources: HashMap<PathBuf, String> = [
        (file.to_path_buf(), source),
        (test_file.to_path_buf(), test),
    ]
    .into_iter()
    .collect();
    mark_calls_on_values(&mut owners, &sources, &[file]);
    let finding = classify_change_with_old(
        file,
        3,
        "        return value + 1",
        Some("        return value - 1"),
        &owners,
        &tests,
    )
    .ok_or("the change must yield a finding")?;
    Ok((
        finding.class,
        finding.ripr.reach.state,
        finding.related_tests.len(),
    ))
}

#[test]
fn a_method_of_an_object_the_test_hands_over_is_not_called_unreached() -> Result<(), String> {
    let field = "class Runner:\n    def __init__(self, spec):\n        self.spec = spec\n\n    def go(self, value):\n        return self.spec.agg(value)\n";
    let made = "def run(kind, value):\n    return kind().agg(value)\n";
    let looked_up = "def run(spec, value):\n    return getattr(spec, 'agg')(value)\n";
    for (rest, body) in [
        (RUN, "    assert run(First(), 1) == 2\n"),
        (RUN, "    spec = First()\n    assert run(spec, 1) == 2\n"),
        (RUN, "    assert run([First()], 1) == 2\n"),
        (made, "    assert run(First, 1) == 2\n"),
        (field, "    assert Runner(First()).go(1) == 2\n"),
        (looked_up, "    assert run(First(), 1) == 2\n"),
    ] {
        assert_eq!(
            class_of(rest, body)?,
            (ExposureClass::StaticUnknown, StageState::Unknown, 0),
            "{rest} {body}"
        );
    }
    Ok(())
}

#[test]
fn a_method_that_no_handed_object_can_run_stays_unreached() -> Result<(), String> {
    let own = "def run(spec, value):\n    return value\n\n\nclass Runner:\n    def go(self):\n        return self.agg(1)\n";
    let comment = "def run(spec, value):\n    # spec.agg(value)\n    return value\n";
    for (rest, body) in [
        (RUN, "    assert run(Other(), 1) == 1\n"),
        (RUN, "    assert First() is not None\n"),
        (RUN, "    assert isinstance(First(), object)\n"),
        (own, "    assert run(First(), 1) == 1\n"),
        (comment, "    assert run(First(), 1) == 1\n"),
    ] {
        assert_eq!(
            class_of(rest, body)?.0,
            ExposureClass::NoStaticPath,
            "{rest} {body}"
        );
    }
    // A direct call keeps its credit.
    let (class, _, related) = class_of(RUN, "    assert First().agg(1) == 2\n")?;
    assert_eq!((class, related), (ExposureClass::Exposed, 1));
    Ok(())
}

#[test]
fn an_object_is_handed_over_only_as_an_argument() {
    for body in [
        "glom(range(10), Group(First()))",
        "run(spec=First(1, 2))",
        "run({'a': First()})",
        "run(agg.First)",
        "spec = agg.First(1)\nrun(\n    1,\n    spec,\n)",
    ] {
        assert!(hands_over(body, "First"), "{body}");
    }
    for body in [
        "First(run(1))",
        "run(First().other)",
        "run(First.name)",
        "with raises(ValueError):\n    First()",
        "assert (First() == 1)",
        "run(FirstOne())",
        "spec = First(1)\nrun(spec.name)",
    ] {
        assert!(!hands_over(body, "First"), "{body}");
    }
}
