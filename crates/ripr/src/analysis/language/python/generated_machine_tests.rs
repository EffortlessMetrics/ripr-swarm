//! Registered Hypothesis state machines (#10761): a bounded
//! `Name = LocalMachine.TestCase` registration whose machine class calls a
//! changed owner with no related test reads `static_unknown`, never the
//! confident `no_static_path`. Every control keeps today's reading.

use super::classify::classify_change_with_old;
use super::generated_machine::attach_generated_machine_reach;
use super::owners_tests::extract_owners;
use super::related_tests::apply_class_facts;
use super::source_facts::extract_source_facts;
use crate::domain::{ExposureClass, Finding, StaticLimitKind};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type Check = Result<(), String>;

const OWNER: &str = "def increment(value):\n    return value + 1\n";
const TEST_FILE: &str = "tests/test_counter.py";

const IMPORTS: &str = "from hypothesis.stateful import RuleBasedStateMachine, invariant, rule\nfrom counter import increment\n\n\n";

const MACHINE: &str = "class CounterMachine(RuleBasedStateMachine):\n    @rule()\n    def advance(self):\n        self.actual = increment(self.actual)\n\n    @invariant()\n    def agrees(self):\n        assert self.actual >= 0\n\n\n";

const REGISTER: &str = "TestCounter = CounterMachine.TestCase\n";

/// The finding for `return value + 2` over `test_src`, and how many
/// registrations the test file's facts recorded.
fn run(test_src: &str) -> Result<(Finding, usize), String> {
    run_files(&[(TEST_FILE, test_src)])
}

fn run_files(test_files: &[(&str, &str)]) -> Result<(Finding, usize), String> {
    let mut owners = extract_owners(Path::new("counter.py"), OWNER);
    apply_class_facts(&mut owners);
    let mut tests = Vec::new();
    let mut machines = BTreeMap::new();
    let mut collected = 0;
    for (file, source) in test_files {
        let facts = extract_source_facts(Path::new(file), source);
        collected += facts.generated_machines.len();
        if !facts.generated_machines.is_empty() {
            machines.insert(PathBuf::from(file), facts.generated_machines);
        }
        tests.extend(facts.tests);
    }
    let changed = BTreeSet::from([PathBuf::from("counter.py")]);
    attach_generated_machine_reach(&mut owners, &machines, &changed);
    let finding = classify_change_with_old(
        Path::new("counter.py"),
        2,
        "    return value + 2",
        Some("    return value + 1"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "the change must yield a finding".to_string())?;
    Ok((finding, collected))
}

fn machine_file(imports: &str, machine: &str, tail: &str) -> String {
    format!("{imports}{machine}{tail}")
}

fn expect_registered(src: &str) -> Check {
    let (finding, collected) = run(src)?;
    if collected != 1 {
        return Err(format!(
            "one registration must be recorded, got {collected}"
        ));
    }
    if finding.class != ExposureClass::StaticUnknown {
        return Err(format!("expected static_unknown, got {:?}", finding.class));
    }
    if finding.static_limit_kind != Some(StaticLimitKind::PropertyBasedTest) {
        return Err(format!("unexpected limit {:?}", finding.static_limit_kind));
    }
    let missing = finding.missing.join("\n");
    for needed in [
        "TestCounter = CounterMachine.TestCase",
        "`CounterMachine`",
        "tests/test_counter.py",
        "generated Hypothesis state-machine test",
        "does not claim that no test reaches the owner",
    ] {
        if !missing.contains(needed) {
            return Err(format!("missing text lacks `{needed}`: {missing}"));
        }
    }
    if missing.contains("add a pytest or unittest test") || missing.contains("no Python test") {
        return Err(format!("no-test advice leaked: {missing}"));
    }
    if finding
        .recommended_next_step
        .is_some_and(|step| step.contains("node id"))
    {
        return Err("an invented selector leaked".to_string());
    }
    Ok(())
}

/// The finding keeps `no_static_path`; `collected` is how many registrations
/// the facts recorded, so the row reaches the guard it names.
fn expect_unchanged(src: &str, collected: usize) -> Check {
    let (finding, got) = run(src)?;
    if got != collected {
        return Err(format!(
            "expected {collected} recorded registration(s), got {got}"
        ));
    }
    if finding.class != ExposureClass::NoStaticPath {
        return Err(format!("expected no_static_path, got {:?}", finding.class));
    }
    if finding.static_limit_kind.is_some() {
        return Err(format!("unexpected limit {:?}", finding.static_limit_kind));
    }
    Ok(())
}

#[test]
fn registered_machine_reads_static_unknown() -> Check {
    expect_registered(&machine_file(IMPORTS, MACHINE, REGISTER))
}

#[test]
fn registered_machine_with_settings_attribute_reads_static_unknown() -> Check {
    let tail = format!("{REGISTER}TestCounter.settings = None\n");
    expect_registered(&machine_file(IMPORTS, MACHINE, &tail))
}

#[test]
fn reach_stage_is_unknown_not_no() -> Check {
    let (finding, _) = run(&machine_file(IMPORTS, MACHINE, REGISTER))?;
    let reach = finding.ripr.reach;
    if reach.state != crate::domain::StageState::Unknown {
        return Err(format!("reach must be unknown: {reach:?}"));
    }
    Ok(())
}

#[test]
fn import_forms_resolve_the_machine_base() -> Check {
    let aliased = "from hypothesis.stateful import RuleBasedStateMachine as Machine, rule\nfrom counter import increment\n\n\n";
    let module_alias = "import hypothesis.stateful as hs\nfrom counter import increment\n\n\n";
    let from_package = "from hypothesis import stateful\nfrom counter import increment\n\n\n";
    expect_registered(&machine_file(
        aliased,
        &MACHINE.replace("(RuleBasedStateMachine)", "(Machine)"),
        REGISTER,
    ))?;
    expect_registered(&machine_file(
        module_alias,
        &MACHINE.replace("(RuleBasedStateMachine)", "(hs.RuleBasedStateMachine)"),
        REGISTER,
    ))?;
    expect_registered(&machine_file(
        from_package,
        &MACHINE.replace(
            "(RuleBasedStateMachine)",
            "(stateful.RuleBasedStateMachine)",
        ),
        REGISTER,
    ))
}

#[test]
fn unregistered_machine_keeps_no_static_path() -> Check {
    expect_unchanged(&machine_file(IMPORTS, MACHINE, ""), 0)
}

#[test]
fn registration_of_a_non_machine_class_keeps_no_static_path() -> Check {
    let plain = "class Other:\n    TestCase = object\n\n\nTestCounter = Other.TestCase\n";
    expect_unchanged(&machine_file(IMPORTS, MACHINE, plain), 0)?;
    // A `unittest.TestCase` subclass is not a machine. Its own test method
    // relates the owner, so only the registration count is read here.
    let unittest_like = "import unittest\n\n\nclass Base(unittest.TestCase):\n    def test_a(self):\n        increment(1)\n\n\nTestCounter = Base.TestCase\n";
    let (finding, collected) = run(&machine_file(IMPORTS, "", unittest_like))?;
    if collected != 0 || finding.static_limit_kind == Some(StaticLimitKind::PropertyBasedTest) {
        return Err("a unittest.TestCase registration must not record a machine".to_string());
    }
    Ok(())
}

#[test]
fn registration_pytest_does_not_collect_keeps_no_static_path() -> Check {
    // Not a `Test` name: pytest's default class pattern skips it.
    for name in ["Counter", "_TestCounter", "M2"] {
        let register = format!("{name} = CounterMachine.TestCase\n");
        expect_unchanged(&machine_file(IMPORTS, MACHINE, &register), 0)?;
    }
    // `__test__` written on the registration or on the machine class.
    for tail in [
        "TestCounter.__test__ = False\n",
        "CounterMachine.__test__ = False\n",
        "TestCounter.__test__: bool = False\n",
    ] {
        let register = format!("{REGISTER}{tail}");
        expect_unchanged(&machine_file(IMPORTS, MACHINE, &register), 0)?;
    }
    let flagged = MACHINE.replace(
        "(RuleBasedStateMachine):\n",
        "(RuleBasedStateMachine):\n    __test__ = False\n\n",
    );
    expect_unchanged(&machine_file(IMPORTS, &flagged, REGISTER), 0)?;
    // Positive control: another attribute write keeps the registration.
    let settings = format!("{REGISTER}TestCounter.settings = None\n");
    expect_registered(&machine_file(IMPORTS, MACHINE, &settings))
}

#[test]
fn locally_defined_or_foreign_base_keeps_no_static_path() -> Check {
    let local = "from counter import increment\n\n\nclass RuleBasedStateMachine:\n    pass\n\n\n";
    expect_unchanged(&machine_file(local, MACHINE, REGISTER), 0)?;
    let foreign = "from mylib import RuleBasedStateMachine\nfrom counter import increment\n\n\n";
    expect_unchanged(&machine_file(foreign, MACHINE, REGISTER), 0)?;
    let foreign_module = "import mylib.stateful as hs\nfrom counter import increment\n\n\n";
    expect_unchanged(
        &machine_file(
            foreign_module,
            &MACHINE.replace("(RuleBasedStateMachine)", "(hs.RuleBasedStateMachine)"),
            REGISTER,
        ),
        0,
    )
}

#[test]
fn rebound_base_name_keeps_no_static_path() -> Check {
    let rebound = format!("{IMPORTS}RuleBasedStateMachine = object\n\n\n");
    expect_unchanged(&machine_file(&rebound, MACHINE, REGISTER), 0)
}

#[test]
fn rebound_registration_or_machine_keeps_no_static_path() -> Check {
    let twice = format!("{REGISTER}TestCounter = None\n");
    expect_unchanged(&machine_file(IMPORTS, MACHINE, &twice), 0)?;
    let machine_rebound = format!("{REGISTER}CounterMachine = None\n");
    expect_unchanged(&machine_file(IMPORTS, MACHINE, &machine_rebound), 0)
}

#[test]
fn registration_outside_module_level_keeps_no_static_path() -> Check {
    let in_function =
        "def register():\n    TestCounter = CounterMachine.TestCase\n    return TestCounter\n";
    expect_unchanged(&machine_file(IMPORTS, MACHINE, in_function), 0)?;
    let in_if = "if True:\n    TestCounter = CounterMachine.TestCase\n";
    expect_unchanged(&machine_file(IMPORTS, MACHINE, in_if), 0)?;
    let in_class = "class Holder:\n    TestCounter = CounterMachine.TestCase\n";
    expect_unchanged(&machine_file(IMPORTS, MACHINE, in_class), 0)
}

#[test]
fn extra_base_or_class_body_test_case_keeps_no_static_path() -> Check {
    let two_bases = MACHINE.replace("(RuleBasedStateMachine)", "(RuleBasedStateMachine, object)");
    expect_unchanged(&machine_file(IMPORTS, &two_bases, REGISTER), 0)?;
    let shadowed = MACHINE.replace("    @rule()", "    TestCase = object\n\n    @rule()");
    expect_unchanged(&machine_file(IMPORTS, &shadowed, REGISTER), 0)
}

#[test]
fn owner_named_only_in_comment_or_string_keeps_no_static_path() -> Check {
    let hidden = "class CounterMachine(RuleBasedStateMachine):\n    \"\"\"Calls increment(1) one day.\"\"\"\n\n    # increment(2)\n    @rule()\n    def advance(self):\n        self.label = \"increment(3)\"\n\n\n";
    expect_unchanged(&machine_file(IMPORTS, hidden, REGISTER), 1)
}

#[test]
fn machine_not_naming_the_owner_keeps_no_static_path() -> Check {
    let other = MACHINE.replace("increment(", "decrement(");
    expect_unchanged(&machine_file(IMPORTS, &other, REGISTER), 1)
}

#[test]
fn owner_bound_to_another_module_keeps_no_static_path() -> Check {
    let imports = "from hypothesis.stateful import RuleBasedStateMachine, invariant, rule\nfrom other import increment\n\n\n";
    expect_unchanged(&machine_file(imports, MACHINE, REGISTER), 1)
}

#[test]
fn run_state_machine_as_test_in_a_plain_test_is_unchanged() -> Check {
    let plain = "from hypothesis.stateful import run_state_machine_as_test\n\n\ndef test_machine():\n    run_state_machine_as_test(CounterMachine)\n";
    expect_unchanged(&machine_file(IMPORTS, MACHINE, plain), 0)
}

#[test]
fn owner_with_an_ordinary_related_test_keeps_its_reading() -> Check {
    let ordinary =
        "from counter import increment\n\n\ndef test_increment():\n    assert increment(1) == 2\n";
    let machine = machine_file(IMPORTS, MACHINE, REGISTER);
    let (alone, _) = run_files(&[("tests/test_ordinary.py", ordinary)])?;
    let (both, collected) =
        run_files(&[("tests/test_ordinary.py", ordinary), (TEST_FILE, &machine)])?;
    if collected != 1 {
        return Err("the registration must be recorded beside the ordinary test".to_string());
    }
    if alone.class != both.class
        || alone.missing != both.missing
        || alone.evidence != both.evidence
        || alone.static_limit_kind != both.static_limit_kind
        || both.static_limit_kind == Some(StaticLimitKind::PropertyBasedTest)
    {
        return Err(format!("reading moved: {alone:?} vs {both:?}"));
    }
    Ok(())
}
