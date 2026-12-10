use super::super::source_facts::extract_source_facts;
use super::*;

const SIMPLE: &str = "from hypothesis.stateful import RuleBasedStateMachine as Base\nfrom counter import increment\n\nclass Machine(Base):\n    pass\n\nTestCounter = Machine.TestCase\n";

#[test]
fn recognizes_stable_hypothesis_registration_without_indexing_a_generated_test()
-> Result<(), String> {
    let file = Path::new("tests/test_counter.py");
    for (imports, base) in [
        (
            "from hypothesis.stateful import RuleBasedStateMachine as Base",
            "Base",
        ),
        (
            "from hypothesis import stateful as st",
            "st.RuleBasedStateMachine",
        ),
        (
            "import hypothesis.stateful as st",
            "st.RuleBasedStateMachine",
        ),
    ] {
        let src = SIMPLE
            .replace(
                "from hypothesis.stateful import RuleBasedStateMachine as Base",
                imports,
            )
            .replace("Machine(Base)", &format!("Machine({base})"));
        let facts = extract_source_facts(file, &src);
        let group = facts
            .generated_tests
            .ok_or_else(|| format!("missing registration for {imports}"))?;
        assert_eq!(
            group.registrations,
            [Registration {
                name: "TestCounter".into(),
                line: 7
            }]
        );
        assert!(facts.tests.is_empty());
        assert!(group.relevant(Path::new("counter.py")));
        assert!(!group.relevant(Path::new("other.py")));
    }
    Ok(())
}

#[test]
fn unrelated_properties_rebindings_and_unregistered_machines_have_no_framework_authority() {
    let file = Path::new("tests/test_counter.py");
    for src in [
        SIMPLE.replace("TestCounter = Machine.TestCase", ""),
        SIMPLE.replace("from hypothesis.stateful", "from another.stateful"),
        SIMPLE.replace("class Machine(Base)", "Base = object\nclass Machine(Base)"),
        SIMPLE.replace("    pass", "    TestCase = object"),
        SIMPLE.replace("Machine.TestCase", "make(Machine).TestCase"),
        SIMPLE.replace("Machine.TestCase", "Other.TestCase"),
        format!("{SIMPLE}\nTestCounter = object\n"),
        format!("{SIMPLE}\nMachine.TestCase = object\n"),
        format!("# {}\n", SIMPLE.lines().collect::<Vec<_>>().join(" ")),
        format!("description = {SIMPLE:?}\n"),
    ] {
        assert!(
            extract_source_facts(file, &src).generated_tests.is_none(),
            "{src}"
        );
    }
}

#[test]
fn qualification_through_stateful_requires_the_framework_package_attribute() {
    let file = Path::new("tests/test_counter.py");
    let source = "import hypothesis.stateful\n\
        from types import SimpleNamespace\n\
        from unittest import TestCase\n\
        class LocalBase:\n    TestCase = TestCase\n\
        other = SimpleNamespace()\n\
        other.stateful = SimpleNamespace(RuleBasedStateMachine=LocalBase)\n\
        class Machine(hypothesis.stateful.RuleBasedStateMachine):\n    pass\n\
        TestMachine = Machine.TestCase\n";
    assert!(extract_source_facts(file, source).generated_tests.is_some());
    let replaced = source.replace("other.stateful =", "hypothesis.stateful =");
    assert!(
        extract_source_facts(file, &replaced)
            .generated_tests
            .is_none()
    );
}

#[test]
fn unknown_import_relevance_is_retained() {
    let src = SIMPLE.replace(
        "    pass",
        "    def step(self):\n        return __import__(self.module)",
    );
    let facts = extract_source_facts(Path::new("tests/test_counter.py"), &src);
    assert!(
        facts
            .generated_tests
            .is_some_and(|g| g.relevant(Path::new("other.py")))
    );
}

#[test]
fn generated_registration_relevance_follows_local_helpers_and_preserves_unrelated_files()
-> Result<(), String> {
    let registration = SIMPLE.replace(
        "from counter import increment",
        "from other import increment",
    );
    for (helper, affected, unrelated) in [
        (Some("from counter import increment\n"), true, false),
        (
            Some("def increment(value):\n    return value + 1\n"),
            false,
            false,
        ),
        (
            Some(
                "import importlib\ndef increment(value):\n    return importlib.import_module(target).increment(value)\n",
            ),
            true,
            true,
        ),
        (Some("from external_plugin import increment\n"), true, true),
        (
            Some("from tests.vendor_support import increment\n"),
            true,
            true,
        ),
        (Some("from tests import test_counter\n"), false, false),
        (
            Some(
                "def increment(value, *, eval=False):\n    if eval:\n        return 0\n    return value + 1\n",
            ),
            false,
            false,
        ),
        (
            Some(
                "from importlib import import_module as load\ndef increment(value):\n    return load(target).increment(value)\n",
            ),
            true,
            true,
        ),
        (
            Some(
                "class Mode:\n    def eval(self):\n        return 1\ndef increment(value):\n    return value + Mode().eval()\n",
            ),
            false,
            false,
        ),
        (
            Some(
                "import importlib as il\nload = il.import_module\ndef increment(value):\n    return load(target).increment(value)\n",
            ),
            true,
            true,
        ),
        (None, true, true),
    ] {
        let test_file = Path::new("tests/test_counter.py");
        let paths = [
            test_file,
            Path::new("other.py"),
            Path::new("counter.py"),
            Path::new("unrelated.py"),
        ];
        let facts = extract_source_facts(test_file, &registration);
        let mut groups = vec![
            facts
                .generated_tests
                .ok_or("expected a state-machine registration")?,
        ];
        expand(&mut groups, paths.into_iter(), |path| {
            if path == Path::new("other.py") {
                helper
            } else {
                Some("")
            }
        });
        assert_eq!(
            groups[0].relevant(Path::new("counter.py")),
            affected,
            "{helper:?}"
        );
        assert_eq!(
            groups[0].relevant(Path::new("unrelated.py")),
            unrelated,
            "{helper:?}"
        );
    }
    Ok(())
}
