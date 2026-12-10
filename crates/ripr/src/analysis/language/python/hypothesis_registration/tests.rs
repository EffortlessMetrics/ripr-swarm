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
