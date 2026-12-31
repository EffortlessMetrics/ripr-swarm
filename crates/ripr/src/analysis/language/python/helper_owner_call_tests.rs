#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the weak `helper_owner_call` relation (#4568): a test that calls
//! a same-module caller of a changed top-level helper, when no test calls the
//! helper itself, is related with reach-only evidence and never earns an
//! oracle or `exposed`.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use crate::domain::RelatedTestMiss;
use std::path::Path;

const VERSION_PY: &str = "def _validate_epoch(epoch):\n    if epoch >= 0:\n        return epoch\n    raise ValueError('bad')\n\n\nclass Version:\n    def __init__(self, text):\n        self.epoch = _validate_epoch(int(text))\n";
const VERSION_TEST_PY: &str = "from src.version import Version\n\n\ndef test_epoch_zero():\n    assert Version('0').epoch == 0\n";

fn finding_for(source: &str, tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/version.py"), source);
    let tests = extract_tests(Path::new("tests/test_version.py"), tests_source);
    classify_change(
        Path::new("src/version.py"),
        2,
        "    if epoch >= 0:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

fn helper_relations(source: &str, tests_source: &str, helper: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/version.py"), source);
    let tests = extract_tests(Path::new("tests/test_version.py"), tests_source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == helper)
        .ok_or_else(|| format!("fixture must parse owner `{helper}`"))?;
    Ok(
        related_tests::helper_owner_call_candidates(owner, &owners, &tests)
            .iter()
            .map(|helper| {
                format!(
                    "{} via {} as {}",
                    helper.candidate.test.name,
                    helper.caller,
                    helper.candidate.relation.as_str()
                )
            })
            .collect(),
    )
}

#[test]
fn given_a_test_that_constructs_the_caller_class_when_the_private_helper_changes_then_the_caller_is_named_and_no_gap_is_claimed()
-> Result<(), String> {
    let finding = finding_for(VERSION_PY, VERSION_TEST_PY)?;

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.related_tests.len(), 1);
    let row = &finding.related_tests[0];
    assert_eq!(row.name, "test_epoch_zero");
    // #17855: the caller-side assertion is shown, never graded.
    assert_eq!(
        row.oracle.as_deref(),
        Some("assert Version('0').epoch == 0"),
        "a helper_owner_call row shows the assertion on the caller's result"
    );
    assert_eq!(row.oracle_strength, OracleStrength::Unknown);
    assert_eq!(row.miss, Some(RelatedTestMiss::ObservationUnconfirmed));
    for expected in [
        "related_test_relation: helper_owner_call (test_epoch_zero)",
        "related_test_uncertain: helper_owner_call (test_epoch_zero)",
        "helper_owner_call: Version.__init__ calls _validate_epoch (test_epoch_zero)",
    ] {
        assert!(
            finding.evidence.iter().any(|line| line == expected),
            "missing `{expected}` in {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_only_caller_tests_when_the_helper_changes_then_the_limit_names_the_callers()
-> Result<(), String> {
    let finding = finding_for(VERSION_PY, VERSION_TEST_PY)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert_eq!(finding.canonical_gap, None);
    let limit = "static_limit python_transitive_reach_unresolved: related tests reach `_validate_epoch` only through its callers (`Version.__init__`)";
    assert!(
        finding.evidence.iter().any(|line| line == limit),
        "{:?}",
        finding.evidence
    );

    // Tests that cannot notice the change, or that call the helper, keep
    // their own findings.
    let skipped = VERSION_TEST_PY.replace("def test", "@pytest.mark.skip\ndef test");
    let patched = "from src.version import Version\n\n\ndef test_epoch(monkeypatch):\n    monkeypatch.setattr(\"src.version._validate_epoch\", lambda epoch: 0)\n    assert Version('0').epoch == 0\n";
    let direct = "from src.version import Version, _validate_epoch\n\n\ndef test_direct():\n    assert _validate_epoch(0)\n\n\ndef test_epoch():\n    assert Version('0').epoch == 0\n";
    for (case, tests, class) in [
        (
            "skipped",
            format!("import pytest\n{skipped}"),
            ExposureClass::WeaklyExposed,
        ),
        (
            "patched",
            patched.to_string(),
            ExposureClass::ReachableUnrevealed,
        ),
        ("direct", direct.to_string(), ExposureClass::WeaklyExposed),
    ] {
        let finding = finding_for(VERSION_PY, &tests)?;
        assert_eq!(finding.class, class, "{case}: {finding:?}");
        assert_eq!(finding.static_limit_kind, None, "{case}");
    }
    Ok(())
}

#[test]
fn given_no_caller_test_when_the_private_helper_changes_then_it_stays_no_static_path()
-> Result<(), String> {
    let unrelated = "from src.version import Version\n\n\ndef test_other():\n    assert 1 == 1\n";
    let finding = finding_for(VERSION_PY, unrelated)?;

    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

/// `helper` and its caller `run`, below `header`.
fn module_with(header: &str, footer: &str) -> String {
    format!(
        "{header}def helper(name):\n    return name == 'x'\n\n\ndef run(name):\n    return helper(name)\n{footer}"
    )
}

const RUN_TEST: &str =
    "from src.version import run\n\n\ndef test_run():\n    assert run('x') is True\n";

#[test]
fn given_a_file_that_spells_a_dynamic_writer_when_a_helper_changes_then_its_callers_test_relates()
-> Result<(), String> {
    for header in [
        "_SET = object.__setattr__\n\n\n",
        "def store(target, value):\n    setattr(target, 'value', value)\n\n\n",
        "def fields(target):\n    return target.__dict__\n\n\n",
        "import sys\n\n\ndef loaded(name):\n    return name in sys.modules\n\n\n",
        "from os.path import *\n\n\n",
    ] {
        assert_eq!(
            helper_relations(&module_with(header, ""), RUN_TEST, "helper")?,
            ["test_run via run as helper_owner_call"],
            "{header}"
        );
    }
    Ok(())
}

/// `h` and its forwarder `f`, with the boundary edit `>` to `>=` in `h`.
fn forwarded_boundary_class(footer: &str) -> Result<ExposureClass, String> {
    let source = format!(
        "def h(x):\n    if x >= 10:\n        return 'big'\n    return 'small'\n\n\ndef f(x):\n    return h(x)\n{footer}"
    );
    let tests = "from src.version import f, h\n\n\ndef test_h():\n    assert h(3) == 'small'\n\n\ndef test_f():\n    assert f(10) == 'big'\n";
    let owners = extract_owners(Path::new("src/version.py"), &source);
    let tests = extract_tests(Path::new("tests/test_version.py"), tests);
    classify_change_with_source(
        Path::new("src/version.py"),
        2,
        "    if x >= 10:",
        Some("    if x > 10:"),
        &owners,
        &tests,
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

/// A forwarder passes its test's input on only while both names are known to
/// stay bound (#21238): `from other import *` may replace `h`.
#[test]
fn given_a_forwarder_in_a_file_whose_bindings_are_not_known_then_its_input_gives_no_credit()
-> Result<(), String> {
    assert_eq!(forwarded_boundary_class("")?, ExposureClass::Exposed);
    for footer in [
        "from other import *\n",
        "import sys\nsetattr(sys.modules[__name__], 'h', lambda x: 'big')\n",
        "globals()['f'] = lambda x: 'big'\n",
    ] {
        assert_ne!(
            forwarded_boundary_class(footer)?,
            ExposureClass::Exposed,
            "{footer}"
        );
    }
    Ok(())
}

#[test]
fn given_a_file_that_spells_a_dynamic_writer_when_the_helper_is_rebound_then_no_relation_exists()
-> Result<(), String> {
    let header = "_SET = object.__setattr__\n\n\n";
    for footer in [
        "\n\nhelper = str.isupper\n",
        "\n\ndef helper(name):\n    return False\n",
        "\n\ndef swap():\n    global helper\n    helper = str.isupper\n",
        "\n\nimport src.version\nsrc.version.helper = str.isupper\n",
    ] {
        let relations = helper_relations(&module_with(header, footer), RUN_TEST, "helper")?;
        assert!(relations.is_empty(), "{footer}: {relations:?}");
    }
    Ok(())
}

#[test]
fn given_a_function_nested_in_a_helper_when_a_test_calls_the_helpers_caller_then_it_relates()
-> Result<(), String> {
    let function = "def _kept(names):\n    def inner(name):\n        return name == 'x'\n    return [n for n in names if not inner(n)]\n\n\ndef kept(names):\n    return _kept(names)\n";
    let test = "from src.version import kept\n\n\ndef test_kept():\n    assert kept(['a', 'x']) == ['a']\n";
    assert_eq!(
        helper_relations(function, test, "_kept.inner")?,
        ["test_kept via kept as helper_owner_call"]
    );
    let method = "class Names:\n    def _kept(self, names):\n        def inner(name):\n            return name == 'x'\n        return [n for n in names if not inner(n)]\n\n    def kept(self, names):\n        return self._kept(names)\n";
    let test = "from src.version import Names\n\n\ndef test_kept():\n    assert Names().kept(['a', 'x']) == ['a']\n";
    assert_eq!(
        helper_relations(method, test, "Names._kept.inner")?,
        ["test_kept via Names.kept as helper_owner_call"]
    );
    Ok(())
}

#[test]
fn given_a_nested_function_its_parent_never_calls_when_the_parents_caller_is_tested_then_no_relation()
-> Result<(), String> {
    let source = "def _kept(names):\n    def inner(name):\n        return name == 'x'\n    return list(names)\n\n\ndef kept(names):\n    return _kept(names)\n";
    let test = "from src.version import kept\n\n\ndef test_kept():\n    assert kept(['a', 'x']) == ['a', 'x']\n";
    let relations = helper_relations(source, test, "_kept.inner")?;
    assert!(relations.is_empty(), "{relations:?}");
    Ok(())
}

#[test]
fn given_a_chain_of_top_level_callers_then_the_relation_follows_bounded_hops() -> Result<(), String>
{
    let source = "def leaf(x):\n    return x > 0\n\n\ndef mid(x):\n    return leaf(x)\n\n\ndef top(x):\n    return mid(x)\n";
    let tests = "from src.version import top\n\n\ndef test_top():\n    assert top(1)\n";
    assert_eq!(
        helper_relations(source, tests, "leaf")?,
        vec!["test_top via top as helper_owner_call".to_string()]
    );
    Ok(())
}

/// `leaf`, then `depth` functions `f1..f<depth>` where `f1` calls `leaf` and
/// each later one calls the one before it.
fn caller_chain(depth: usize) -> String {
    let mut source = String::from("def leaf(x):\n    return x > 0\n");
    for hop in 1..=depth {
        let callee = if hop == 1 {
            "leaf".to_string()
        } else {
            format!("f{}", hop - 1)
        };
        source.push_str(&format!("\n\ndef f{hop}(x):\n    return {callee}(x)\n"));
    }
    source
}

fn chain_finding(source: &str, tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/version.py"), source);
    let tests = extract_tests(Path::new("tests/test_version.py"), tests_source);
    classify_change(
        Path::new("src/version.py"),
        2,
        "    return x > 0",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed leaf line".to_string())
}

#[test]
fn given_a_test_six_calls_above_the_helper_then_it_is_reach_only_and_never_exposed()
-> Result<(), String> {
    // #18927: tomli's tests call `loads`, six bare-name calls above
    // `parse_hex_char`.
    let source = caller_chain(6);
    let tests = "from src.version import f6\n\n\ndef test_top():\n    assert f6(1) == True\n";
    assert_eq!(
        helper_relations(&source, tests, "leaf")?,
        vec!["test_top via f6 as helper_owner_call".to_string()]
    );

    let finding = chain_finding(&source, tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert_eq!(finding.related_tests.len(), 1);
    let row = &finding.related_tests[0];
    assert_eq!(row.name, "test_top");
    // #17855: the entry-point assertion is shown, never graded.
    assert_eq!(row.oracle.as_deref(), Some("assert f6(1) == True"));
    assert_eq!(
        row.oracle_strength,
        OracleStrength::Unknown,
        "an exact assertion on the entry point is not an oracle for the leaf"
    );
    Ok(())
}

#[test]
fn given_the_deepest_followed_caller_then_the_relation_is_made() -> Result<(), String> {
    let depth = related_tests::MAX_HELPER_CALLER_DEPTH;
    let source = caller_chain(depth);
    let tests =
        format!("from src.version import f{depth}\n\n\ndef test_top():\n    assert f{depth}(1)\n");
    assert_eq!(
        helper_relations(&source, &tests, "leaf")?,
        vec![format!("test_top via f{depth} as helper_owner_call")]
    );
    let finding = chain_finding(&source, &tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

#[test]
fn given_a_caller_past_the_depth_bound_then_the_edit_is_unresolved_not_a_gap() -> Result<(), String>
{
    let past = related_tests::MAX_HELPER_CALLER_DEPTH + 1;
    let source = caller_chain(past);
    let tests =
        format!("from src.version import f{past}\n\n\ndef test_top():\n    assert f{past}(1)\n");
    assert!(
        helper_relations(&source, &tests, "leaf")?.is_empty(),
        "a caller past the bound is not followed"
    );

    let finding = chain_finding(&source, &tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(finding.related_tests.is_empty(), "no reach is credited");
    // #19639: a caller past the bound may lead a test here, so the reach
    // stage says reach is not established rather than "0 related tests".
    let reach = &finding.ripr.reach;
    assert_eq!(reach.state, crate::domain::StageState::Unknown, "{reach:?}");
    assert!(
        reach.summary.contains("test reach is not established")
            && !reach.summary.contains("0 related"),
        "{reach:?}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.starts_with("Static limit `python_transitive_reach_unresolved`")),
        "{:?}",
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.starts_with(classify::NO_PYTHON_TEST_REFERENCE_PREFIX)),
        "the finding must not say no test references the helper: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn given_a_fully_followed_chain_no_test_calls_then_it_stays_a_silent_no_static_path()
-> Result<(), String> {
    // The limitation is for a walk a bound stopped; a chain followed to its
    // end with no test on it is a gap.
    let source = caller_chain(related_tests::MAX_HELPER_CALLER_DEPTH);
    let tests = "def test_other():\n    assert 1 == 1\n";
    let finding = chain_finding(&source, tests)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.static_limit_kind, None);
    Ok(())
}

#[test]
fn given_mutually_recursive_callers_then_each_is_followed_once() -> Result<(), String> {
    // tomli: `parse_value`, `parse_array` and `parse_inline_table` call one
    // another.
    let source = "def leaf(x):\n    return x > 0\n\n\ndef value(x):\n    return array(x) or leaf(x)\n\n\ndef array(x):\n    return table(x)\n\n\ndef table(x):\n    return value(x) or leaf(x)\n\n\ndef loads(x):\n    return value(x)\n";
    let tests = "from src.version import loads\n\n\ndef test_loads():\n    assert loads(1)\n";
    assert_eq!(
        helper_relations(source, tests, "leaf")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    // A cycle with no test on it ends, and is not read as a cut walk.
    let owners = extract_owners(Path::new("src/version.py"), source);
    let leaf = owners
        .iter()
        .find(|owner| owner.qualified_name == "leaf")
        .ok_or("fixture must parse owner `leaf`")?;
    assert!(!related_tests::helper_caller_chain_cut(leaf, &owners, None));
    Ok(())
}

#[test]
fn given_more_callers_than_the_walk_follows_then_the_nearest_are_kept_and_the_rest_unresolved()
-> Result<(), String> {
    let wide = related_tests::MAX_HELPER_CALLERS + 1;
    let mut source = String::from("def leaf(x):\n    return x > 0\n");
    for index in 0..wide {
        source.push_str(&format!("\n\ndef c{index:03}(x):\n    return leaf(x)\n"));
    }
    let last = wide - 1;
    // A followed caller keeps the weak relation.
    let near = "from src.version import c000\n\n\ndef test_near():\n    assert c000(1)\n";
    assert_eq!(
        helper_relations(&source, near, "leaf")?,
        vec!["test_near via c000 as helper_owner_call".to_string()]
    );
    let finding = chain_finding(&source, near)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert_eq!(finding.related_tests.len(), 1);

    // The caller past the cap is not followed, and the edit is not a gap.
    let far = format!(
        "from src.version import c{last:03}\n\n\ndef test_far():\n    assert c{last:03}(1)\n"
    );
    assert!(helper_relations(&source, &far, "leaf")?.is_empty());
    let finding = chain_finding(&source, &far)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

fn wide_callers(count: usize) -> String {
    let mut source = String::from("def leaf(x):\n    return x > 0\n");
    for index in 0..count {
        source.push_str(&format!("\n\ndef c{index:03}(x):\n    return leaf(x)\n"));
    }
    source
}

#[test]
fn given_exactly_as_many_callers_as_the_walk_follows_then_nothing_is_cut() -> Result<(), String> {
    let count = related_tests::MAX_HELPER_CALLERS;
    let source = wide_callers(count);
    let last = count - 1;
    let tests = format!(
        "from src.version import c{last:03}\n\n\ndef test_last():\n    assert c{last:03}(1)\n"
    );
    assert_eq!(
        helper_relations(&source, &tests, "leaf")?,
        vec![format!("test_last via c{last:03} as helper_owner_call")]
    );
    // With every caller followed and no test on any, the edit is a gap.
    let finding = chain_finding(&source, "def test_other():\n    assert 1 == 1\n")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.static_limit_kind, None);
    Ok(())
}

#[test]
fn given_the_cap_reached_at_the_end_of_a_hop_then_a_caller_on_the_next_hop_is_cut()
-> Result<(), String> {
    let mut source = wide_callers(related_tests::MAX_HELPER_CALLERS);
    source.push_str("\n\ndef top(x):\n    return c000(x)\n");
    let tests = "from src.version import top\n\n\ndef test_top():\n    assert top(1)\n";
    assert!(helper_relations(&source, tests, "leaf")?.is_empty());
    let finding = chain_finding(&source, tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

#[test]
fn given_a_duplicate_helper_name_past_the_bound_then_no_limit_is_named() -> Result<(), String> {
    // The walk is not made for a name two definitions share, so no bound
    // stopped it.
    let mut source = caller_chain(related_tests::MAX_HELPER_CALLER_DEPTH + 1);
    source.push_str("\n\ndef leaf(x):\n    return x > 1\n");
    let owners = extract_owners(Path::new("src/version.py"), &source);
    let leaf = owners
        .iter()
        .find(|owner| owner.qualified_name == "leaf")
        .ok_or("fixture must parse owner `leaf`")?;
    assert!(!related_tests::helper_caller_chain_cut(leaf, &owners, None));
    Ok(())
}

#[test]
fn given_a_method_that_calls_a_deep_caller_then_a_test_of_the_method_is_reach_only()
-> Result<(), String> {
    let mut source = caller_chain(5);
    source.push_str("\n\nclass Box:\n    def check(self, x):\n        return f5(x)\n");
    let tests =
        "from src.version import Box\n\n\ndef test_box():\n    assert Box().check(1) == True\n";
    assert_eq!(
        helper_relations(&source, tests, "leaf")?,
        vec!["test_box via Box.check as helper_owner_call".to_string()]
    );
    let finding = chain_finding(&source, tests)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    let row = &finding.related_tests[0];
    assert_eq!(row.oracle.as_deref(), Some("assert Box().check(1) == True"));
    assert_eq!(row.oracle_strength, OracleStrength::Unknown);
    Ok(())
}

#[test]
fn given_a_test_that_calls_the_helper_directly_then_no_helper_relation_is_added()
-> Result<(), String> {
    let tests = "from src.version import Version, _validate_epoch\n\n\ndef test_direct():\n    assert _validate_epoch(0) == 0\n\n\ndef test_via_class():\n    assert Version('0').epoch == 0\n";
    let finding = finding_for(VERSION_PY, tests)?;

    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, vec!["test_direct"], "{:?}", finding.evidence);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("helper_owner_call")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_an_edge_that_is_not_a_bare_module_call_then_no_helper_relation_is_made()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    // (parameters of `make`, body of `make`)
    let cases = [
        ("x", "    return other._validate_epoch(x)\n"),
        (
            "x",
            "    # _validate_epoch(x)\n    return '_validate_epoch(x)'\n",
        ),
        ("x, _validate_epoch", "    return _validate_epoch(x)\n"),
        (
            "x",
            "    _validate_epoch = len\n    return _validate_epoch(x)\n",
        ),
    ];
    for (params, body) in cases {
        let source = format!(
            "def _validate_epoch(epoch):\n    return epoch >= 0\n\n\ndef make({params}):\n{body}"
        );
        assert!(
            helper_relations(&source, tests, "_validate_epoch")?.is_empty(),
            "no edge expected for body {body:?} with parameters {params:?}"
        );
    }
    // The unshadowed bare call is the control that proves the cases above
    // fail on the edge, not on the fixture.
    let control = "def _validate_epoch(epoch):\n    return epoch >= 0\n\n\ndef make(x):\n    return _validate_epoch(x)\n";
    assert_eq!(
        helper_relations(control, tests, "_validate_epoch")?,
        vec!["test_make via make as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_decorated_caller_then_no_helper_relation_is_made() -> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let plain = "def helper(x):\n    return x > 0\n\n\ndef make(x):\n    return helper(x)\n";
    assert_eq!(
        helper_relations(plain, tests, "helper")?,
        vec!["test_make via make as helper_owner_call".to_string()]
    );
    // An imported `functools` memoization decorator runs the function, so it
    // is followed (#19076); a decorator the adapter cannot read is not.
    let memoized = "import functools\n\n\ndef helper(x):\n    return x > 0\n\n\n@functools.lru_cache\ndef make(x):\n    return helper(x)\n";
    assert_eq!(
        helper_relations(memoized, tests, "helper")?,
        vec!["test_make via make as helper_owner_call".to_string()]
    );
    let opaque = "from vendor import validator\n\n\ndef helper(x):\n    return x > 0\n\n\n@validator\ndef make(x):\n    return helper(x)\n";
    assert!(helper_relations(opaque, tests, "helper")?.is_empty());
    Ok(())
}

const LOGGED: &str = "import functools\n\n\ndef logged(fn):\n    @functools.wraps(fn)\n    def inner(*args, **kwargs):\n        return fn(*args, **kwargs)\n    return inner\n\n\ndef helper(x):\n    return x > 0\n\n\n";

#[test]
fn given_a_forwarding_decorator_on_the_caller_then_the_helper_is_followed() -> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let source = format!("{LOGGED}@logged\ndef make(x):\n    return helper(x)\n");
    assert_eq!(
        helper_relations(&source, tests, "helper")?,
        vec!["test_make via make as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_decorator_that_replaces_or_rewrites_the_call_then_the_helper_is_not_followed()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    for wrapper in [
        // Returns something other than the wrapped function's result.
        "def logged(fn):\n    def inner(*args, **kwargs):\n        return True\n    return inner\n",
        // Changes the arguments.
        "def logged(fn):\n    def inner(*args, **kwargs):\n        return fn(0)\n    return inner\n",
        // Returns something other than the wrapper.
        "def logged(fn):\n    return 3\n",
        // Comes from another module.
        "from vendor import logged\n",
    ] {
        let source = format!(
            "{wrapper}\n\ndef helper(x):\n    return x > 0\n\n\n@logged\ndef make(x):\n    return helper(x)\n"
        );
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{wrapper}"
        );
    }
    Ok(())
}

#[test]
fn given_a_helper_reached_only_through_an_opaque_decorated_caller_then_the_limit_is_named()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let source = "from vendor import validator\n\n\ndef helper(x):\n    return x > 0\n\n\n@validator\ndef make(x):\n    return helper(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    let all_tests = extract_tests(Path::new("tests/test_version.py"), tests);
    let finding = classify_change(
        Path::new("src/version.py"),
        5,
        "    return x > 0",
        &owners,
        &all_tests,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DecoratorIndirection)
    );
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        finding.related_tests.is_empty(),
        "an opaque decorator grants no reach"
    );
    // No test of the decorated caller: the silent gap stays honest.
    let no_caller_test = extract_tests(
        Path::new("tests/test_version.py"),
        "def test_other():\n    assert 1 == 1\n",
    );
    let finding = classify_change(
        Path::new("src/version.py"),
        5,
        "    return x > 0",
        &owners,
        &no_caller_test,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn given_a_rebound_memoization_decorator_name_then_the_helper_is_not_followed() -> Result<(), String>
{
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let body = "def helper(x):\n    return x > 0\n\n\n";
    let tail = "\ndef make(x):\n    return helper(x)\n";
    // Genuine spellings are still followed.
    for (head, decorator) in [
        ("from functools import cache\n\n\n", "@cache"),
        (
            "import functools\n\n\n",
            "@functools.lru_cache(maxsize=None)",
        ),
    ] {
        let source = format!("{head}{body}{decorator}{tail}");
        assert_eq!(
            helper_relations(&source, tests, "helper")?.len(),
            1,
            "{decorator}"
        );
    }
    // A later rebinding of the decorator's name replaces the stdlib one.
    for (head, decorator) in [
        (
            "from functools import cache\n\n\ndef cache(fn):\n    return lambda *a, **k: True\n\n\n",
            "@cache",
        ),
        (
            "import functools\n\nfunctools = FakeFt()\n\n\n",
            "@functools.cache",
        ),
        (
            "from functools import cache\n\ncache = make_fake()\n\n\n",
            "@cache",
        ),
        (
            "import functools\n\nfunctools.cache = make_fake()\n\n\n",
            "@functools.cache",
        ),
    ] {
        let source = format!("{head}{body}{decorator}{tail}");
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{head}{decorator}"
        );
    }
    Ok(())
}

#[test]
fn given_unreadable_or_stacked_decorators_then_no_helper_relation_is_made() -> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    for decorator in [
        "@registry[\"x\"]",
        "@(lambda f: f)",
        "@decos[0]",
        "@staticmethod\n@other",
        "@async_def",
        "@property(x)",
    ] {
        let source = format!(
            "def helper(x):\n    return x > 0\n\n\n{decorator}\ndef make(x):\n    return helper(x)\n"
        );
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{decorator}"
        );
    }
    Ok(())
}

#[test]
fn given_binding_or_async_wrappers_then_a_helper_relation_is_still_made() -> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let source = "def helper(x):\n    return x > 0\n\n\n@staticmethod\n@classmethod\ndef make(x):\n    return helper(x)\n";
    assert_eq!(helper_relations(source, tests, "helper")?.len(), 1);
    for header in [
        "@property\ndef make(x):",
        "@classmethod\ndef make(x):",
        "async def make(x):",
    ] {
        let source =
            format!("def helper(x):\n    return x > 0\n\n\n{header}\n    return helper(x)\n");
        assert_eq!(
            helper_relations(&source, tests, "helper")?.len(),
            1,
            "{header}"
        );
    }
    Ok(())
}

#[test]
fn given_call_text_inside_a_docstring_then_contains_call_name_ignores_it() {
    assert!(!related_tests::contains_call_name(
        "\"\"\"\nhelper(1)\n\"\"\"\nx = 1\n",
        "helper"
    ));
    assert!(related_tests::contains_call_name(
        "x = helper(1)\n",
        "helper"
    ));
}

#[test]
fn given_a_duplicate_helper_definition_then_no_helper_relation_is_made() -> Result<(), String> {
    let source = "def helper(x):\n    return x > 0\n\n\ndef helper(x):\n    return x >= 0\n\n\ndef make(x):\n    return helper(x)\n";
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    assert!(helper_relations(source, tests, "helper")?.is_empty());
    Ok(())
}

#[test]
fn given_a_method_called_on_an_untyped_object_then_no_helper_relation_is_made() -> Result<(), String>
{
    let source = "class Box:\n    def check(self, x):\n        return x > 0\n\n\ndef make(x, box=None):\n    return box.check(x)\n";
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    assert!(helper_relations(source, tests, "Box.check")?.is_empty());
    Ok(())
}

#[test]
fn given_a_skipped_caller_test_then_the_helper_relation_is_activation_limited() -> Result<(), String>
{
    let tests = "import pytest\nfrom src.version import Version\n\n\n@pytest.mark.skip(reason='x')\ndef test_epoch_zero():\n    assert Version('0').epoch == 0\n";
    assert_eq!(
        helper_relations(VERSION_PY, tests, "_validate_epoch")?,
        vec!["test_epoch_zero via Version.__init__ as test_activation_unestablished".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_triple_quote_inside_a_single_line_string_or_comment_then_a_later_call_is_kept() {
    for prefix in [
        "text = '\"\"\"'\n",
        "text = \"'''\"\n",
        "# \"\"\" opens nothing\n",
        "text = 'it\\'s \"\"\"'\n",
    ] {
        let body = format!("{prefix}helper(1)\n");
        assert!(
            related_tests::contains_call_name(&body, "helper"),
            "{prefix}"
        );
    }
    let docstring = "\"\"\"\nmentions helper(1)\n\"\"\"\nx = 1\n";
    assert!(!related_tests::contains_call_name(docstring, "helper"));
    let after = "\"\"\"doc\"\"\"\nhelper(1)\n";
    assert!(related_tests::contains_call_name(after, "helper"));
}

#[test]
fn given_a_backslash_continued_string_then_a_call_on_the_continuation_line_is_hidden() {
    let continued = "x = \"about \\\nhelper(1)\"\n";
    assert!(!related_tests::contains_call_name(continued, "helper"));
    let after = "x = \"about \\\nmore\"\nhelper(1)\n";
    assert!(related_tests::contains_call_name(after, "helper"));
}

fn sees_call(body: &str) -> bool {
    related_tests::contains_call_name(body, "helper")
}

#[test]
fn given_a_multiline_f_string_replacement_field_then_a_call_inside_it_is_kept() {
    for body in [
        "assert f\"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        "assert f'''value: {\n    helper(1)\n}''' == x\n",
        "assert F\"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        "assert rf\"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        "assert fR\"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        "assert f\"\"\"a {x}\nb {\n    helper(1)\n}\"\"\" == x\n",
        "assert f\"\"\"{{literal}} {\n    helper(1)\n}\"\"\" == x\n",
        "assert f\"\"\"{\n    wrap(\n        helper(1)\n    )\n}\"\"\" == x\n",
        "assert f\"\"\"{x:{\n    helper(1)\n}}\"\"\" == x\n",
    ] {
        assert!(sees_call(body), "{body}");
    }
}

#[test]
fn given_text_outside_an_f_string_field_then_a_call_shaped_mention_stays_hidden() {
    for body in [
        // Not an f-string: braces are plain text.
        "assert \"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        "assert b\"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        // A space-separated `f` is not a prefix.
        "f = 1\nassert f + \"\"\"value: {\n    helper(1)\n}\"\"\" == x\n",
        // Text before, between and after the fields.
        "assert f\"\"\"value:\n    helper(1) is text\n{x}\"\"\" == x\n",
        "assert f\"\"\"{x}\n    helper(1) is text\n\"\"\" == x\n",
        "assert f\"\"\"{x} and\n    helper(1) is text {y}\"\"\" == x\n",
        // Doubled braces are literal text, not a field.
        "assert f\"\"\"a {{\n    helper(1)\n}}\"\"\" == x\n",
        // A nested string literal in a field is not a call.
        "assert f\"\"\"{\n    \"helper(1)\"\n}\"\"\" == x\n",
        // A field never closed before the string ends does not open code.
        "assert f\"\"\"{\n    helper(1)\n\"\"\" == x\n",
        // A docstring is still a docstring.
        "\"\"\"\nhelper(1)\n\"\"\"\n",
    ] {
        assert!(!sees_call(body), "{body}");
    }
    // The call after the f-string closes is visible again.
    assert!(sees_call("x = f\"\"\"{y}\n\"\"\"\nhelper(1)\n"));
    assert!(sees_call("x = f\"\"\"{\n    y\n}\"\"\"\nhelper(1)\n"));
}

#[test]
fn given_literal_format_spec_text_then_a_call_shaped_mention_stays_hidden() {
    for body in [
        "assert f\"\"\"value:\n{1:\n    helper(1)\n}\n\"\"\" == x\n",
        "assert f'''value:\n{1:\n    helper(1)\n}\n''' == x\n",
        "assert f\"\"\"{x:>\n helper(1)\n}\"\"\" == x\n",
        "assert f\"\"\"{x!r:\n helper(1)\n}\"\"\" == x\n",
        // Literal text after a nested field inside the spec.
        "assert f\"\"\"{x:{w}\n helper(1)\n}\"\"\" == x\n",
        // Unsure whether a colon is the spec colon: hide.
        "assert f\"\"\"{x:=\n helper(1)\n}\"\"\" == x\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
}

#[test]
fn given_a_nested_triple_quoted_literal_in_a_field_then_its_text_stays_hidden() {
    for body in [
        "assert f\"\"\"v\n{\n    '''\n    helper(1)\n    '''\n}\"\"\" == x\n",
        "assert f'''v\n{\n    \"\"\"\n    helper(1)\n    \"\"\"\n}''' == x\n",
        // Literal braces inside the nested literal do not unbalance the field.
        "assert f\"\"\"v\n{ len('''\n  { helper(1) }\n  }''') }\"\"\" == x\n",
        // Unterminated nested literal: the field never closes, hide the rest.
        "assert f\"\"\"v\n{\n    '''\n    helper(1)\n}\"\"\" == x\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    // A call after the nested literal in the same field stays visible.
    assert!(sees_call(
        "assert f\"\"\"v\n{\n    '''\n    text\n    '''\n    + str(helper(1))\n}\"\"\" == x\n"
    ));
}

#[test]
fn given_a_comment_or_same_delimiter_literal_in_a_field_then_the_rest_stays_hidden() {
    for body in [
        // A bracket in a 3.12 field comment must not unbalance the field.
        "assert f\"\"\"\n{x  # (\n}\nhelper(1)\n}}\n\"\"\" == y\n",
        "assert f\"\"\"\n{x  # {\n}\nhelper(1)\n}}\n\"\"\" == y\n",
        // The string's own delimiter nested in a field (3.12).
        "x = f\"\"\"{\n  \"\"\"\n  helper(0)\n  \"\"\"\n}\"\"\"\n",
        "x = f'''{\n  '''\n  helper(0)\n  '''\n}'''\n",
        "x = f\"\"\"{x:\n  \"\"\"\n  helper(0)\n  \"\"\"\n}\"\"\"\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    // A `#` in format-spec text is literal and does not hide a later call.
    assert!(sees_call("x = f\"\"\"{x:#x}\"\"\"\nhelper(1)\n"));
}

#[test]
fn given_a_nested_f_string_in_a_field_then_only_its_live_fields_are_visible() {
    for body in [
        "assert f\"\"\"outer:\n{\nf'''inner:\n{\nlive(1)\n}\n'''\n}\n\"\"\" == x\n",
        "assert f'''outer:\n{\nf\"\"\"inner:\n{\nlive(1)\n}\n\"\"\"\n}\n''' == x\n",
        "assert f\"\"\"outer:\r\n{\r\nrf'''inner:\r\n{\r\nlive(1)\r\n}\r\n'''\r\n}\r\n\"\"\" == x\r\n",
        "assert f\"\"\"outer:\n{\nFR'''inner:\n{x:{\nlive(1)\n}}\n'''\n}\n\"\"\" == x\n",
    ] {
        assert!(related_tests::contains_call_name(body, "live"), "{body:?}");
    }
    for body in [
        // Text, spec text, `{{` and plain nested literals stay hidden.
        "assert f\"\"\"out:\n{\nf'''inner:\nlive(1)\n'''\n}\n\"\"\" == x\n",
        "assert f\"\"\"out:\n{\nf'''inner:\n{{\nlive(1)\n}}\n'''\n}\n\"\"\" == x\n",
        "assert f\"\"\"out:\n{\nf'''inner:\n{x:\nlive(1)\n}\n'''\n}\n\"\"\" == x\n",
        "assert f\"\"\"out:\n{\n'''inner:\n{\nlive(1)\n}\n'''\n}\n\"\"\" == x\n",
        "assert f\"\"\"out:\n{\nb'''inner:\n{\nlive(1)\n}\n'''\n}\n\"\"\" == x\n",
        // A comment inside the nested field.
        "assert f\"\"\"out:\n{\nf'''in:\n{x # (\n}\nlive(1)\n}}\n'''\n}\n\"\"\" == x\n",
    ] {
        assert!(!related_tests::contains_call_name(body, "live"), "{body:?}");
    }
}

#[test]
fn given_real_field_expressions_then_calls_in_them_stay_visible() {
    for body in [
        "assert f\"\"\"v\n{\n    helper(1)\n}\"\"\" == x\n",
        "assert f\"\"\"v\n{helper(1):>10}\"\"\" == x\n",
        "assert f\"\"\"v\n{\n    helper(1)!r:>10}\"\"\" == x\n",
        "assert f\"\"\"v\n{x:{\n    helper(1)\n}}\"\"\" == x\n",
        "assert f\"\"\"v\n{x:>{helper(1)}}\"\"\" == x\n",
        "assert f\"\"\"v\n{ {1: helper(1)}[1] }\"\"\" == x\n",
        "assert f\"\"\"v\n{\n    data[1:helper(1)]\n}\"\"\" == x\n",
        "assert f\"\"\"v\n{ (lambda: helper(1))() }\"\"\" == x\n",
        "assert f\"\"\"v\n{ 1 if x else helper(1) }\"\"\" == x\n",
    ] {
        assert!(sees_call(body), "{body:?}");
    }
}

#[test]
fn given_crlf_inside_a_triple_quoted_f_string_then_fields_and_text_are_classified() {
    assert!(sees_call(
        "assert f\"\"\"value: {\r\n    helper(1)\r\n}\"\"\" == x\r\n"
    ));
    assert!(!sees_call(
        "assert f\"\"\"value:\r\n    helper(1) is text\r\n{y}\"\"\" == x\r\n"
    ));
    assert!(!sees_call(
        "assert f\"\"\"value:\r\n{1:\r\n    helper(1)\r\n}\r\n\"\"\" == x\r\n"
    ));
    assert!(sees_call("x = f\"\"\"{y}\r\n\"\"\"\r\nhelper(1)\r\n"));
}

#[test]
fn given_mixed_case_raw_f_prefixes_then_fields_are_code_and_text_is_hidden() {
    for prefix in ["fr", "Fr", "rF", "FR", "rf", "Rf", "fR", "RF"] {
        let field = format!("assert {prefix}\"\"\"value: {{\n    helper(1)\n}}\"\"\" == x\n");
        assert!(sees_call(&field), "{field:?}");
        let text =
            format!("assert {prefix}\"\"\"value:\n    helper(1) is text\n{{y}}\"\"\" == x\n");
        assert!(!sees_call(&text), "{text:?}");
    }
}

fn direct_call_finding(tests_source: &str) -> Result<Finding, String> {
    let source = "def helper(x):\n    return x + 1\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    let tests = extract_tests(Path::new("tests/test_version.py"), tests_source);
    if tests.len() != 1 {
        return Err(format!(
            "the parser must admit exactly one test: {tests_source:?}"
        ));
    }
    classify_change(
        Path::new("src/version.py"),
        2,
        "    return x + 1",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

/// Indent every line that is not already indented, so the whole row stays in
/// the test function body.
fn indent_into_test_body(body: &str) -> String {
    body.split_inclusive('\n')
        .map(|line| {
            if line.starts_with("    ") {
                line.to_string()
            } else {
                format!("    {line}")
            }
        })
        .collect()
}

fn call_credit(finding: &Finding) -> bool {
    finding.class == ExposureClass::Exposed
        || finding
            .related_tests
            .iter()
            .any(|row| row.oracle.is_some() || row.oracle_strength != OracleStrength::Unknown)
        || finding
            .evidence
            .iter()
            .any(|line| line.contains("syntactic_call"))
}

#[test]
fn given_literal_spec_or_nested_literal_text_then_the_classifier_credits_no_call()
-> Result<(), String> {
    for body in [
        "    assert f\"\"\"value:\n{Fmt():\n    helper(0)\n}\n\"\"\" == 'v'\n",
        "    assert f\"\"\"value:\n{1:\n    helper(0)\n}\n\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{\n    '''\n    helper(0)\n    '''\n}\"\"\" == 'v'\n",
        "    assert f'''v\n{\n    \"\"\"\n    helper(0)\n    \"\"\"\n}''' == 'v'\n",
        "    assert f\"\"\"v\n{ len('''\n  { helper(0) }\n  }''') }\"\"\" == 'v'\n",
    ] {
        let body = indent_into_test_body(body);
        let tests = format!("from src.version import helper\n\n\ndef test_x():\n{body}");
        let finding = direct_call_finding(&tests)?;
        assert!(!call_credit(&finding), "{body:?}: {finding:?}");
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{body:?}");
    }
    Ok(())
}

#[test]
fn given_real_field_calls_then_the_classifier_credits_a_syntactic_call() -> Result<(), String> {
    for body in [
        "    assert f\"\"\"v\n{\n    helper(0)\n}\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{x:{\n    helper(0)\n}}\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{ {1: helper(0)}[1] }\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{ data[\n    1:helper(0)] }\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{ (lambda:\n    helper(0))() }\"\"\" == 'v'\n",
        "    assert f\"\"\"v\n{ \"}\"\n    + str(helper(0)) }\"\"\" == 'v'\n",
    ] {
        let body = indent_into_test_body(body);
        let tests = format!("from src.version import helper\n\n\ndef test_x():\n{body}");
        let finding = direct_call_finding(&tests)?;
        assert!(call_credit(&finding), "{body:?}: {finding:?}");
    }
    Ok(())
}

#[test]
fn given_a_backslash_continued_string_containing_triple_quotes_then_later_calls_are_kept() {
    for body in [
        "x = 'begin \\\n\"\"\"'\nassert helper(1)\n",
        "x = \"begin \\\n'''\"\nassert helper(1)\n",
        "x = 'begin \\\r\n\"\"\"'\r\nassert helper(1)\r\n",
        "x = 'a \\\n b \\\n \"\"\"'\nhelper(1)\n",
    ] {
        assert!(sees_call(body), "{body:?}");
    }
    assert!(!sees_call("x = 'begin \\\n\"\"\"helper(1)'\n"));
    assert!(!sees_call("x = 'begin \\\r\n\"\"\"helper(1)'\r\n"));
}

#[test]
fn given_crlf_line_endings_then_a_continued_string_hides_its_continuation_line() {
    assert!(!sees_call("x = \"about \\\r\nhelper(1)\"\r\n"));
    assert!(!sees_call("x = \"about \\\r\nmore \\\r\nhelper(1)\"\r\n"));
    assert!(sees_call("x = \"about \\\r\nmore\"\r\nhelper(1)\r\n"));
    // Without a backslash the CRLF ends the string line.
    assert!(sees_call("x = \"about\"\r\nhelper(1)\r\n"));
}

#[test]
fn given_a_backslash_before_a_brace_in_an_f_string_then_the_brace_still_lexes() {
    for body in [
        // `\{{` is a literal backslash and an escaped brace: no field.
        "x = f\"\"\"\n\\{{\nhelper(1)\n}}\"\"\"\n",
        "x = f'''\n\\{{x}}\nhelper(1)\n'''\n",
        "x = f\"\"\"\\}}\nhelper(1)\n\"\"\"\n",
        // The same text in a nested f-string literal in a field.
        "x = f\"\"\"{\nf'''\n\\{{\nhelper(1)\n}}'''\n}\"\"\"\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    for body in [
        // `\{` is a literal backslash and a real field.
        "x = f\"\"\"\n\\{\nhelper(1)\n}\"\"\"\n",
        "x = f'''\n\\{\nhelper(1)\n}'''\n",
        "x = f\"\"\"{\nf'''\n\\{\nhelper(1)\n}'''\n}\"\"\"\n",
    ] {
        assert!(sees_call(body), "{body:?}");
    }
    // A backslash still escapes an ordinary character, and a non-f string
    // keeps hiding its braces.
    assert!(!sees_call("x = \"\"\"\n\\{\nhelper(1)\n}\"\"\"\n"));
    assert!(!sees_call("x = f\"\"\"\n\\\"\"\"\nhelper(1)\n\"\"\"\n"));
}

#[test]
fn given_a_backslash_before_a_brace_then_the_classifier_credits_only_a_real_field()
-> Result<(), String> {
    let negative = direct_call_finding(
        "from src.version import helper\n\n\ndef test_x():\n    assert f\"\"\"\n    \\{{\n    helper(0)\n    }}\"\"\" == 'v'\n",
    )?;
    assert!(!call_credit(&negative), "{negative:?}");
    assert_eq!(negative.class, ExposureClass::NoStaticPath);
    let positive = direct_call_finding(
        "from src.version import helper\n\n\ndef test_x():\n    assert f\"\"\"\n    \\{\n    helper(0)\n    }\"\"\" == 'v'\n",
    )?;
    assert!(call_credit(&positive), "{positive:?}");
    Ok(())
}

#[test]
fn given_same_quote_nesting_in_a_single_line_f_string_field_then_the_rest_stays_hidden() {
    for body in [
        "x = f\"\"\"\n{ f'x{ 'helper(1)' }z' }\"\"\"\n",
        "x = f'''\n{ f\"x{ \"helper(1)\" }z\" }'''\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    // A single-line f-string without a field of its own is skipped locally.
    assert!(sees_call(
        "x = f\"\"\"{\n  'x'\n  + str(helper(1))\n}\"\"\"\n"
    ));
}

#[test]
fn given_a_single_line_f_string_the_quote_pairing_cannot_follow_then_the_rest_stays_hidden() {
    // Valid on CPython 3.12 with no Call node: `helper(1)` is string text.
    for body in [
        "x = f\"{ \"helper(1)\" }\"\n",
        "x = f\"{y[\"helper(1)\"]}\"\n",
        "x = f'{ 'helper(1)' }'\n",
        "x = rf\"{y[\"helper(1)\"]}\"\n",
        "assert F\"{y[\"helper(1)\"]}\" == x\n",
        "x = f\"{\n    y\n}  helper(1)\"\n",
        "x = f'{\n    y\n}  helper(1)'\n",
        "x = f\"{y:{w}}{ \"helper(1)\" }\"\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
}

#[test]
fn given_an_f_string_the_quote_pairing_can_follow_then_a_real_call_stays_visible() {
    for body in [
        // Ordinary and different-quote nesting pair cleanly.
        "assert f\"{x}\" == helper(1)\n",
        "assert f\"{d['k']}\" == helper(1)\n",
        "assert f'{d[\"k\"]}' == helper(1)\n",
        "assert f\"{{\" == helper(1)\n",
        "assert f\"{x:{w}}\" == helper(1)\n",
        "assert f\"{x}\" + f\"{y}\" == helper(1)\n",
        // A plain string is never an f-string: no field, no ambiguity.
        "assert \"{ \" + helper(1) == x\n",
        "assert perf\"{x}\" == helper(1)\n",
        // A field closed on its own line within a triple-quoted f-string.
        "assert f\"\"\"v\n{\n    helper(1)\n}\"\"\" == x\n",
    ] {
        assert!(sees_call(body), "{body:?}");
    }
}

#[test]
fn given_a_single_line_f_string_the_quote_pairing_can_follow_then_the_classifier_credits_a_real_call()
-> Result<(), String> {
    // Controls: the fix must not withhold credit for a real call after an
    // f-string that pairs cleanly.
    for body in [
        "    assert f\"{x}\" == str(helper(1))\n",
        "    assert f\"{d['k']}\" == str(helper(1))\n",
    ] {
        let body = indent_into_test_body(body);
        let tests = format!("from src.version import helper\n\n\ndef test_x():\n{body}");
        let finding = direct_call_finding(&tests)?;
        assert!(call_credit(&finding), "{body:?}: {finding:?}");
    }
    Ok(())
}

#[test]
fn given_degenerate_single_line_f_string_text_then_the_ambiguity_scan_never_panics() {
    // (text, ambiguous): only a nested own quote or a newline inside a field
    // is ambiguous; unterminated or empty input is not (the open-string rule
    // hides it).
    for (text, ambiguous) in [
        ("", false),
        ("f\"", false),
        ("f\"{", false),
        ("f\"{\"", false),
        ("f\"\\", false),
        ("f\"{\\", false),
        ("f\"}}{{", false),
        ("f'{'", false),
        ("\"{ \"", true),
        ("'{\n", true),
    ] {
        assert_eq!(
            static_limits::single_line_fstring_is_ambiguous(text.chars()),
            ambiguous,
            "{text:?}"
        );
        let _ = static_limits::python_prefix_hides_code(text);
        let _ = related_tests::contains_call_name(text, "helper");
    }
}

#[test]
fn given_an_ambiguous_single_line_f_string_in_the_line_prefix_then_the_prefix_check_hides_it() {
    // Direct pin of the `python_prefix_hides_code` hunk: the prefix is
    // balanced by naive quote pairing yet the f-string is ambiguous.
    for prefix in [
        "x = f\"{ \"",
        "x = f\"{y[\"",
        "x = rf'{ '",
        "assert F\"{ \"a\" }\" == ",
    ] {
        assert!(
            static_limits::python_prefix_hides_code(prefix),
            "{prefix:?}"
        );
    }
    // Controls: cleanly paired f-strings, a plain string and a longer name
    // ending in `f` leave what follows visible.
    for prefix in [
        "x = f\"{y}\" + ",
        "x = f\"{d['k']}\" + ",
        "x = f\"{{\" + ",
        "x = \"{ \" + ",
        "x = perf\"{y}\" + ",
    ] {
        assert!(
            !static_limits::python_prefix_hides_code(prefix),
            "{prefix:?}"
        );
    }
}

fn nested_f_strings(levels: usize) -> String {
    let mut inner = "helper(1)".to_string();
    for level in (1..=levels).rev() {
        let delimiter = if level % 2 == 1 { "'''" } else { "\"\"\"" };
        inner = format!("f{delimiter}{{\n{inner}\n}}{delimiter}");
    }
    format!("x = f\"\"\"{{\n{inner}\n}}\"\"\"\n")
}

#[test]
fn given_deeply_nested_f_strings_then_the_depth_limit_hides_rather_than_exposes() {
    assert!(sees_call(&nested_f_strings(1)));
    assert!(sees_call(&nested_f_strings(4)));
    assert!(!sees_call(&nested_f_strings(5)));
    assert!(!sees_call(&nested_f_strings(8)));
}

#[test]
fn given_degenerate_nested_f_string_text_then_the_call_lexer_never_panics() {
    let inputs = [
        "x = f\"\"\"{\nf'''",
        "x = f\"\"\"{\nf'''abc",
        "x = f\"\"\"{\nf'''\\",
        "x = f\"\"\"{\nf'''\\\u{e9}",
        "x = f\"\"\"{\nf'''\\\u{1f600}{helper(1)}'''\n}\"\"\"",
        "x = f\"\"\"{\nf'''{",
        "x = f\"\"\"{\nf'''{{",
        "x = f\"\"\"{\nf'''\\{",
        "x = f\"\"\"{\nf'''\\}",
        "x = f\"\"\"{\nf'''{x:",
        "x = f\"\"\"{\n'''\\",
        "x = f\"\"\"{ f'x{ 'a",
        "x = f\"\"\"\\",
        "x = f\"\"\"\\{",
        "x = f\"\"\"\\\u{e9}{helper(1)}\"\"\"",
    ];
    for input in inputs {
        let _ = related_tests::contains_call_name(input, "helper");
        for (idx, _) in input.char_indices().chain([(input.len(), ' ')]) {
            let _ = related_tests::python_text_hides_code(input, idx);
        }
    }
}

#[test]
fn given_degenerate_string_text_then_the_call_lexer_never_panics() {
    let inputs = [
        "x = 'a\\",
        "x = 'a\\\r",
        "x = 'a\\\r\n",
        "x = \"\\",
        "\\",
        "x = '\\\u{e9}' helper(1)",
        "x = '\\\u{1f600}'\nhelper(1)\n",
        "x = 'abc",
        "x = 'abc\nhelper(1)\n",
        "x = \"\"\"abc",
        "x = f\"\"\"{",
        "x = f\"\"\"{\n    helper(1)",
        "x = f\"\"\"{{",
        "x = f\"\"\"{ 'a",
        "x = f\"\"\"{ \"\"\"",
        "x = f\"\"\"{\u{e9}\u{1f600}}\"\"\" helper(1)",
        "x = f'''{ '\\",
        "f\"\"\"",
        "\u{e9}f\"\"\"{ helper(1)",
        "\u{e9}\"\"\"{",
        "#",
        "",
    ];
    for input in inputs {
        let _ = related_tests::contains_call_name(input, "helper");
        for (idx, _) in input.char_indices().chain([(input.len(), ' ')]) {
            let _ = related_tests::python_text_hides_code(input, idx);
        }
    }
    // The values that are well-defined.
    assert!(!sees_call("x = 'a\\"));
    assert!(sees_call("helper(1); x = 'a\\"));
    assert!(sees_call("x = '\\\u{e9}' + helper(1)\n"));
    assert!(sees_call("x = 'abc\nhelper(1)\n"));
    assert!(!sees_call("x = 'abc helper(1)"));
}

#[test]
fn given_a_non_ascii_identifier_prefix_then_no_call_of_the_ascii_suffix_is_seen() {
    for prefix in ["\u{e9}", "\u{3b4}", "e\u{301}"] {
        for newline in ["\n", "\r\n"] {
            let field = format!(
                "assert f\"\"\"v{newline}{{{newline}{prefix}helper(0){newline}}}\"\"\" == x{newline}"
            );
            assert!(!sees_call(&field), "{field:?}");
            let plain = format!("assert {prefix}helper(0) == x{newline}");
            assert!(!sees_call(&plain), "{plain:?}");
        }
    }
    // A real call in the same field, and a non-identifier neighbour, stay seen.
    assert!(sees_call("assert f\"\"\"v\n{\nhelper(0)\n}\"\"\" == x\n"));
    assert!(sees_call("assert (helper(0)) == x\n"));
    assert!(sees_call("assert \u{e9} + helper(0) == x\n"));
    assert!(!sees_call("assert other.helper(0) == x\n"));
    assert!(!sees_call("assert nothelper(0) == x\n"));
    assert!(!sees_call("assert helper\u{e9}(0) == x\n"));
}

#[test]
fn given_a_non_ascii_identifier_prefix_then_the_classifier_credits_no_call() -> Result<(), String> {
    for prefix in ["\u{e9}", "\u{3b4}"] {
        for newline in ["\n", "\r\n"] {
            for body in [
                format!(
                    "    assert f\"\"\"v{newline}    {{{newline}    {prefix}helper(0){newline}    }}\"\"\" == 'v'{newline}"
                ),
                format!("    assert {prefix}helper(0) == 'v'{newline}"),
            ] {
                let tests = format!(
                    "from src.version import helper{newline}{newline}{newline}def test_x():{newline}{body}"
                );
                let finding = direct_call_finding(&tests)?;
                assert!(!call_credit(&finding), "{body:?}: {finding:?}");
                assert_eq!(finding.class, ExposureClass::NoStaticPath, "{body:?}");
            }
        }
    }
    let real = direct_call_finding(
        "from src.version import helper\n\n\ndef test_x():\n    assert f\"\"\"v\n    {\n    helper(0)\n    }\"\"\" == 'v'\n",
    )?;
    assert!(call_credit(&real), "{real:?}");
    Ok(())
}

#[test]
fn given_a_non_ascii_prefixed_call_in_a_caller_then_no_helper_edge_is_made() -> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_x():\n    assert make() == 1\n";
    for prefix in ["\u{e9}", "\u{3b4}"] {
        for newline in ["\n", "\r\n"] {
            let source = format!(
                "def helper(x):{newline}    return x + 1{newline}{newline}{newline}def make():{newline}    return f\"\"\"v{newline}{{{newline}{prefix}helper(0){newline}}}\"\"\"{newline}"
            );
            let relations = helper_relations(&source, tests, "helper")?;
            assert!(relations.is_empty(), "{prefix:?}: {relations:?}");
        }
    }
    let source = "def helper(x):\n    return x + 1\n\n\ndef make():\n    return f\"\"\"v\n{\nhelper(0)\n}\"\"\"\n";
    let relations = helper_relations(source, tests, "helper")?;
    assert_eq!(relations, ["test_x via make as helper_owner_call"]);
    Ok(())
}

#[test]
fn given_non_identifier_non_ascii_neighbours_then_the_call_is_an_intentional_miss() {
    // Pinned: a non-ASCII neighbour is treated as part of the identifier, so
    // these are not seen as a call of `helper`. They cannot occur in valid code
    // outside strings and comments, so the cost is a miss, never a credit.
    for body in [
        "assert \u{d7}helper(0) == x\n",
        "assert \u{a0}helper(0) == x\n",
        "assert f\"\"\"v\n{\n\u{d7}helper(0)\n}\"\"\" == x\n",
        "assert f\"\"\"v\n{\n\u{a0}helper(0)\n}\"\"\" == x\n",
        "assert f\"\"\"v\r\n{\r\n\u{a0}helper(0)\r\n}\"\"\" == x\r\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
}

#[test]
fn given_crlf_positive_controls_then_real_calls_stay_seen() {
    for body in [
        "assert f\"\"\"v\r\n{\r\nhelper(0)\r\n}\"\"\" == x\r\n",
        "assert (helper(0)) == x\r\n",
        "assert \u{e9} + helper(0) == x\r\n",
        "assert f\"\"\"v\r\n{\r\n\u{e9} + helper(0)\r\n}\"\"\" == x\r\n",
    ] {
        assert!(sees_call(body), "{body:?}");
    }
    assert!(!sees_call("assert other.helper(0) == x\r\n"));
    assert!(!sees_call("assert nothelper(0) == x\r\n"));
}

#[test]
fn given_an_ordinary_literal_after_an_identifier_suffix_then_it_is_never_scanned_as_an_f_string() {
    // Valid on CPython (no Call node): a keyword directly before a plain
    // triple-quoted literal. The prefix is the whole identifier run, so `if`,
    // `elif` and `or` are not f-prefixes and the braces stay plain text.
    for body in [
        "x = 1 if\"\"\"\n{\nhelper(1)\n}\n\"\"\" else 2\n",
        "x = 1 if'''\n{\nhelper(1)\n}\n''' else 2\n",
        "x = a or\"\"\"\n{\nhelper(1)\n}\n\"\"\"\n",
        "if flag:\n    pass\nelif\"\"\"\n{\nhelper(1)\n}\n\"\"\":\n    pass\n",
        "x = f\"\"\"\n{\n1 if'''\n{\nhelper(1)\n}\n''' else 2\n}\n\"\"\"\n",
        "x = f\"\"\"\n{\na or'''\n{\nhelper(1)\n}\n'''\n}\n\"\"\"\n",
        "x = 1 if\"\"\"\r\n{\r\nhelper(1)\r\n}\r\n\"\"\" else 2\r\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    // Invalid Python (identifier glued to a string): must not panic or expose.
    for body in [
        "x = perf\"\"\"\n{\nhelper(1)\n}\n\"\"\"\n",
        "x = buf\"\"\"\n{\nhelper(1)\n}\n\"\"\"\n",
        "x = orf\"\"\"\n{\nhelper(1)\n}\n\"\"\"\n",
        "x = \u{e9}f\"\"\"\n{\nhelper(1)\n}\n\"\"\"\n",
        "x = f\"\"\"\n{\norf'''\n{\nhelper(1)\n}\n'''\n}\n\"\"\"\n",
        "x = f\"\"\"\n{\n\u{3b4}rf'''\n{\nhelper(1)\n}\n'''\n}\n\"\"\"\n",
    ] {
        assert!(!sees_call(body), "{body:?}");
    }
    // The genuine prefixes still open fields.
    assert!(sees_call("x = (f\"\"\"\n{\nhelper(1)\n}\n\"\"\")\n"));
    assert!(sees_call(
        "x = 1 if f\"\"\"\n{\nhelper(1)\n}\n\"\"\" else 2\n"
    ));
}

#[test]
fn given_a_large_test_set_then_the_parallel_scan_keeps_the_first_caller_per_test()
-> Result<(), String> {
    // Above the parallel threshold the per-caller scan runs on the rayon
    // workers; the fold must still credit each test to the first caller in
    // hop order and list every reaching test once.
    let source = "def leaf(x):\n    return x > 0\n\n\ndef mid(x):\n    return leaf(x)\n\n\ndef top(x):\n    return mid(x)\n";
    let mut tests = String::from("from src.version import mid, top\n\n");
    for index in 0..600 {
        let call = match index % 3 {
            0 => "mid(1)",
            1 => "top(1)",
            _ => "1 == 1",
        };
        tests.push_str(&format!("\ndef test_{index:03}():\n    assert {call}\n\n"));
    }
    tests.push_str("\ndef test_both():\n    assert mid(1)\n    assert top(1)\n");
    let owners = extract_owners(Path::new("src/version.py"), source);
    let parsed = extract_tests(Path::new("tests/test_version.py"), &tests);
    assert_eq!(parsed.len(), 601, "fixture must parse every test");
    let leaf = owners
        .iter()
        .find(|owner| owner.qualified_name == "leaf")
        .ok_or("fixture must parse owner `leaf`")?;
    let before = related_tests::PARALLEL_HELPER_SCANS.with(std::cell::Cell::get);
    let found = related_tests::helper_owner_call_candidates(leaf, &owners, &parsed);
    assert_eq!(
        related_tests::PARALLEL_HELPER_SCANS.with(std::cell::Cell::get) - before,
        2,
        "each of the two callers must scan on the rayon workers"
    );

    assert_eq!(found.len(), 401, "200 mid + 200 top + test_both");
    let callers: std::collections::BTreeMap<&str, &str> = found
        .iter()
        .map(|helper| (helper.candidate.test.name.as_str(), helper.caller.as_str()))
        .collect();
    assert_eq!(callers.len(), 401, "each test is listed once");
    assert_eq!(callers.get("test_both"), Some(&"mid"));
    assert_eq!(callers.get("test_000"), Some(&"mid"));
    assert_eq!(callers.get("test_001"), Some(&"top"));
    assert_eq!(callers.get("test_002"), None);
    Ok(())
}

const SLUG_PY: &str = "def _truncate(text, max_length):\n    if len(text) <= max_length:\n        return text\n    return text[:max_length - 1]\n\n\ndef _modern(text, max_length):\n    text = text.strip().lower().replace(' ', '-')\n    return _truncate(text, max_length)\n\n\ndef slugify(text, max_length=100):\n    return _modern(text, max_length)\n";
const SLUG_TEST_PY: &str = "import unittest\n\nfrom pkg.slug import slugify\n\n\nclass SlugTest(unittest.TestCase):\n    def test_cut(self):\n        actual = slugify('ab cd', max_length=2)\n        self.assertEqual(actual, 'ab')\n";

fn slug_finding(tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("pkg/slug.py"), SLUG_PY);
    let tests = extract_tests(Path::new("tests/test_slug.py"), tests_source);
    assert!(
        owners.iter().any(|owner| owner.name == "_truncate")
            && owners.iter().any(|owner| owner.name == "_modern")
            && owners.iter().any(|owner| owner.name == "slugify"),
        "fixture must parse all three functions"
    );
    assert_eq!(tests.len(), 1, "fixture must parse the one test");
    classify_change(
        Path::new("pkg/slug.py"),
        4,
        "    return text[:max_length - 1]",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

/// #17855: a test reaching the changed helper two hops away shows the exact
/// assertion it makes on the public call and names the real call chain, but
/// the assertion is never graded, so the finding claims no gap.
#[test]
fn given_a_two_hop_caller_test_then_its_assertion_is_shown_ungraded_and_the_chain_is_named()
-> Result<(), String> {
    let finding = slug_finding(SLUG_TEST_PY)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    let row = &finding.related_tests[0];
    assert_eq!(row.name, "test_cut");
    assert_eq!(
        row.oracle.as_deref(),
        Some("self.assertEqual(actual, 'ab')")
    );
    assert_eq!(row.oracle_kind, OracleKind::ExactValue);
    assert_eq!(row.oracle_strength, OracleStrength::Unknown);
    assert_eq!(row.miss, Some(RelatedTestMiss::ObservationUnconfirmed));
    let expected = "helper_owner_call: slugify calls _truncate through _modern (test_cut)";
    assert!(
        finding.evidence.iter().any(|line| line == expected),
        "missing `{expected}` in {:?}",
        finding.evidence
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line == "helper_owner_call: slugify calls _truncate (test_cut)"),
        "the chain must not read as a direct call: {:?}",
        finding.evidence
    );
    Ok(())
}

/// #17855 control: a caller test with no assertion keeps an empty row; the
/// shown assertion comes only from the test itself.
#[test]
fn given_a_two_hop_caller_test_without_an_assertion_then_the_row_shows_none() -> Result<(), String>
{
    let smoke = "import unittest\n\nfrom pkg.slug import slugify\n\n\nclass SlugTest(unittest.TestCase):\n    def test_cut(self):\n        slugify('ab cd', max_length=2)\n";
    let finding = slug_finding(smoke)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding.related_tests.iter().all(|row| row.oracle.is_none()
            && row.oracle_kind == OracleKind::Unknown
            && row.miss != Some(RelatedTestMiss::ObservationUnconfirmed)),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn given_a_rebound_function_mid_chain_then_the_walk_stops_at_it() -> Result<(), String> {
    // Devin review of #19080: `f4(1)` runs the second `def f1`, which never
    // calls `leaf`, so a test of `f4` does not reach the changed line.
    let tests = "from src.version import f4\n\n\ndef test_top():\n    assert f4(1) == True\n";
    let chain = caller_chain(4);
    assert_eq!(
        helper_relations(&chain, tests, "leaf")?,
        vec!["test_top via f4 as helper_owner_call".to_string()]
    );

    let redefined = format!("{chain}\n\ndef f1(x):\n    return True\n");
    assert_eq!(
        helper_relations(&redefined, tests, "leaf")?,
        Vec::<String>::new()
    );
    let finding = chain_finding(&redefined, tests)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.static_limit_kind, None);

    // A later module-level binding replaces the function the same way.
    let rebound = format!("{chain}\n\nf2 = lambda x: True\n");
    assert_eq!(
        helper_relations(&rebound, tests, "leaf")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn given_functools_without_import_provenance_then_the_helper_is_not_followed() -> Result<(), String>
{
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let body = "def helper(x):\n    return x > 0\n\n\n";
    let tail = "\ndef make(x):\n    return helper(x)\n";
    // No `import functools`: the receiver is an unbound or local name.
    for head in [
        "",
        "class LocalDecorators:\n    def cache(self, fn):\n        return lambda *a, **k: True\n\n\nfunctools = LocalDecorators()\n\n\n",
    ] {
        let source = format!("{head}{body}@functools.cache{tail}");
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{source}"
        );
    }
    // A bare name never imported from functools is not the stdlib decorator.
    let bare = format!("{body}@cache{tail}");
    assert!(helper_relations(&bare, tests, "helper")?.is_empty());
    // `cached_property` turns the function into a descriptor, and an alias
    // does not change the member it imports.
    for head in [
        "from functools import cached_property\n\n\n",
        "from functools import cached_property as lru_cache\n\n\n",
        "import functools\n\n\n",
    ] {
        let decorator = if head.contains("as lru_cache") {
            "@lru_cache"
        } else if head.contains("import functools") {
            "@functools.cached_property"
        } else {
            "@cached_property"
        };
        let source = format!("{head}{body}{decorator}{tail}");
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{source}"
        );
    }
    // Control: the same spelling with `import functools` is followed.
    let control = format!("import functools\n\n\n{body}@functools.cache{tail}");
    assert_eq!(helper_relations(&control, tests, "helper")?.len(), 1);
    Ok(())
}

#[test]
fn given_a_memoization_call_form_that_passes_a_callable_then_the_helper_is_not_followed()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let body = "def helper(x):\n    return x > 0\n\n\n";
    let tail = "\ndef make(x):\n    return helper(x)\n";
    let head = "from functools import cache, lru_cache\n\n\n";
    for decorator in [
        "@cache(replace)",
        "@cache()",
        "@lru_cache(replace)",
        "@lru_cache(maxsize=replace)",
        "@lru_cache(maxsize=replace, typed=True)",
        "@lru_cache(128, True, 1)",
        "@lru_cache(unknown=1)",
    ] {
        let source = format!("{head}{body}{decorator}{tail}");
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{decorator}"
        );
    }
    for decorator in [
        "@cache",
        "@lru_cache",
        "@lru_cache(maxsize=128)",
        "@lru_cache(128)",
        "@lru_cache(None)",
    ] {
        let source = format!("{head}{body}{decorator}{tail}");
        assert_eq!(
            helper_relations(&source, tests, "helper")?.len(),
            1,
            "{decorator}"
        );
    }
    Ok(())
}

/// The `make` owner's decorator opacity as the extractor reads it.
fn make_owner_opacity(source: &str) -> Result<(Option<String>, bool), String> {
    let owners = extract_owners(Path::new("src/version.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "make")
        .ok_or_else(|| format!("fixture must parse the `make` owner: {source}"))?;
    Ok((
        owner.opaque_decorator.clone(),
        !owner.opaque_callees.is_empty(),
    ))
}

#[test]
fn given_an_aliased_or_scope_shadowed_memoization_decorator_then_the_helper_is_not_followed()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let helper = "def helper(x):\n    return x > 0\n\n\n";
    // `cache` imported under the spelling `lru_cache` still takes no call.
    let aliased = format!(
        "from functools import cache as lru_cache\n\n\n{helper}@lru_cache(128)\ndef make(x):\n    return helper(x)\n"
    );
    // A class-scope `def cache` shadows the module import for the method.
    let class_shadow = format!(
        "from functools import cache\n\n\n{helper}class Box:\n    def cache(fn):\n        return fn\n\n    @cache\n    def make(self, x):\n        return helper(x)\n"
    );
    // A parameter named `cache` shadows it for a nested def.
    let param_shadow = format!(
        "from functools import cache\n\n\n{helper}def build(cache):\n    @cache\n    def make(x):\n        return helper(x)\n    return make\n"
    );
    // The module-level control: the same decorator is transparent.
    let control = format!(
        "from functools import cache\n\n\n{helper}@cache\ndef make(x):\n    return helper(x)\n"
    );
    assert_eq!(
        make_owner_opacity(&control)?.0,
        None,
        "a module-level `@cache` is transparent"
    );
    assert_eq!(helper_relations(&control, tests, "helper")?.len(), 1);
    for source in [aliased, class_shadow, param_shadow] {
        let (opaque_decorator, _) = make_owner_opacity(&source)?;
        assert!(
            opaque_decorator.is_some(),
            "the decorator must be opaque: {source}"
        );
        assert!(
            helper_relations(&source, tests, "helper")?.is_empty(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn given_a_nested_helper_behind_an_opaque_decorated_caller_then_no_limit_is_attributed()
-> Result<(), String> {
    let tests = "from src.version import make\n\n\ndef test_make():\n    assert make(1)\n";
    let source = "from vendor import validator\n\n\ndef container():\n    def leaf(x):\n        return x > 0\n    return leaf\n\n\n@validator\ndef make(x):\n    return leaf(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    assert!(
        owners
            .iter()
            .any(|owner| owner.name == "leaf" && owner.qualified_name == "container.leaf"),
        "fixture must parse the nested owner"
    );
    let all_tests = extract_tests(Path::new("tests/test_version.py"), tests);
    let finding = classify_change(
        Path::new("src/version.py"),
        6,
        "        return x > 0",
        &owners,
        &all_tests,
    );
    assert!(
        finding.is_none_or(
            |finding| finding.static_limit_kind != Some(StaticLimitKind::DecoratorIndirection)
        ),
        "a nested owner matches callers only by bare name"
    );
    Ok(())
}

#[test]
fn given_a_test_of_a_caller_above_an_opaque_decorated_caller_then_the_limit_is_named()
-> Result<(), String> {
    // `test -> public_entry -> make (opaque) -> helper` (#19678): the walk
    // continues upstream through `make`, names it and its decorator, and
    // still grants no reach.
    let source = "from vendor import validator\n\n\ndef helper(x):\n    return x > 0\n\n\n@validator\ndef make(x):\n    return helper(x)\n\n\ndef public_entry(x):\n    return make(x)\n\n\ndef outer(x):\n    return public_entry(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    for entry in ["public_entry", "outer"] {
        let tests = format!(
            "from src.version import {entry}\n\n\ndef test_entry():\n    assert {entry}(1)\n"
        );
        let all_tests = extract_tests(Path::new("tests/test_version.py"), &tests);
        let finding = classify_change(
            Path::new("src/version.py"),
            5,
            "    return x > 0",
            &owners,
            &all_tests,
        )
        .ok_or_else(|| "expected a finding".to_string())?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::DecoratorIndirection),
            "{entry}: {finding:?}"
        );
        assert_ne!(finding.class, ExposureClass::NoStaticPath, "{entry}");
        assert!(
            finding.related_tests.is_empty(),
            "an opaque decorator grants no reach"
        );
        assert!(
            finding.evidence.iter().any(|line| line
                == &format!(
                    "static_limit decorator_indirection: `{entry}` reaches `helper` through `make`, decorated with `validator`"
                )),
            "{entry}: {:?}",
            finding.evidence
        );
    }
    // A test of a function that calls none of them keeps the silent gap.
    let tests = "from src.version import helper\n\n\ndef test_other():\n    assert 1 == 1\n";
    let all_tests = extract_tests(Path::new("tests/test_version.py"), tests);
    let finding = classify_change(
        Path::new("src/version.py"),
        5,
        "    return x > 0",
        &owners,
        &all_tests,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn given_a_test_of_a_decorated_function_off_the_path_then_no_limit_is_named() -> Result<(), String>
{
    // The limit needs a path that crosses an opaque edge to the helper
    // (#19780 review): a test of a decorated function that does not reach
    // `helper` names nothing, and the helper keeps its silent gap.
    let source = "from vendor import validator\n\n\ndef helper(x):\n    return x > 0\n\n\n@validator\ndef unrelated(x):\n    return x\n\n\ndef public_entry(x):\n    return unrelated(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    for entry in ["unrelated", "public_entry"] {
        let tests = format!(
            "from src.version import {entry}\n\n\ndef test_entry():\n    assert {entry}(1)\n"
        );
        let all_tests = extract_tests(Path::new("tests/test_version.py"), &tests);
        let finding = classify_change(
            Path::new("src/version.py"),
            5,
            "    return x > 0",
            &owners,
            &all_tests,
        )
        .ok_or_else(|| "expected a finding".to_string())?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{entry}");
        assert_eq!(finding.static_limit_kind, None, "{entry}");
    }
    Ok(())
}

#[test]
fn given_a_caller_matching_a_clean_and_a_crossed_path_then_the_crossed_path_names_the_limit()
-> Result<(), String> {
    // `both` calls `plain` (a clean path to `helper`) and `make` (opaque).
    // `plain` comes first in file order, so a walk that kept only the first
    // matching frontier entry would drop the crossing (#19780 review). The
    // limit is read directly with no related candidates, the state in which
    // the classifier asks for it.
    let source = "from vendor import validator\n\n\ndef helper(x):\n    return x > 0\n\n\ndef plain(x):\n    return helper(x)\n\n\n@validator\ndef make(x):\n    return helper(x)\n\n\ndef both(x):\n    return plain(x) + make(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    let helper = owners
        .iter()
        .find(|owner| owner.name == "helper")
        .ok_or("expected the helper owner")?;
    let tests = "from src.version import both\n\n\ndef test_both():\n    assert both(1)\n";
    let all_tests = extract_tests(Path::new("tests/test_version.py"), tests);
    let limit =
        super::static_limits::opaque_decorated_caller_limit(helper, &owners, &all_tests, &[], None)
            .ok_or("expected the decorator_indirection limit")?;
    assert_eq!(limit.kind, StaticLimitKind::DecoratorIndirection);
    assert_eq!(
        limit.evidence,
        "static_limit decorator_indirection: `both` reaches `helper` through `make`, decorated with `validator`"
    );
    Ok(())
}

fn module_leaf_finding(source: &str, tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/version.py"), source);
    let leaf = owners
        .iter()
        .find(|owner| owner.name == "leaf" && owner.qualified_name == "leaf")
        .ok_or_else(|| "fixture must parse the module `leaf` owner".to_string())?;
    let tests = extract_tests(Path::new("tests/test_version.py"), tests_source);
    classify_change(
        Path::new("src/version.py"),
        leaf.start_line + 1,
        "    return x > 0",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the module `leaf` change".to_string())
}

#[test]
fn given_a_shadowed_local_leaf_behind_an_opaque_decorated_caller_then_no_limit_is_attributed()
-> Result<(), String> {
    let helper = "from vendor import validator\n\n\ndef leaf(x):\n    return x > 0\n\n\n";
    let cases = [
        (
            "nested def",
            format!(
                "{helper}def outer(x):\n    def leaf(x):\n        return x > 0\n\n    @validator\n    def entry(y):\n        return leaf(y)\n\n    return entry(x)\n"
            ),
        ),
        (
            "assignment",
            format!(
                "{helper}def outer(x):\n    leaf = lambda y: y > 0\n\n    @validator\n    def entry(y):\n        return leaf(y)\n\n    return entry(x)\n"
            ),
        ),
        (
            "parameter",
            format!(
                "{helper}def outer(leaf):\n    @validator\n    def entry(y):\n        return leaf(y)\n\n    return entry(1)\n"
            ),
        ),
        (
            "middle nesting",
            format!(
                "{helper}def outer(x):\n    def middle():\n        def leaf(y):\n            return y > 0\n\n        @validator\n        def entry(z):\n            return leaf(z)\n\n        return entry\n\n    return middle()(x)\n"
            ),
        ),
        (
            "class method in shadowing outer",
            format!(
                "{helper}def outer(x):\n    def leaf(y):\n        return y > 0\n\n    class Holder:\n        @validator\n        def entry(self, y):\n            return leaf(y)\n\n    return Holder().entry(x)\n"
            ),
        ),
    ];
    let tests = "from src.version import outer\n\n\ndef test_outer():\n    assert outer(1)\n";
    for (label, source) in cases {
        let finding = module_leaf_finding(&source, tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
        assert_eq!(finding.static_limit_kind, None, "{label}");
    }
    Ok(())
}

#[test]
fn given_an_unshadowed_module_leaf_behind_an_opaque_decorated_caller_then_the_limit_is_named()
-> Result<(), String> {
    let source = "from vendor import validator\n\n\ndef leaf(x):\n    return x > 0\n\n\n@validator\ndef make(x):\n    return leaf(x)\n\n\ndef public_entry(x):\n    return make(x)\n";
    let tests =
        "from src.version import public_entry\n\n\ndef test_entry():\n    assert public_entry(1)\n";
    let finding = module_leaf_finding(source, tests)?;
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DecoratorIndirection)
    );
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        finding.evidence.iter().any(|line| {
            line == "static_limit decorator_indirection: `public_entry` reaches `leaf` through `make`, decorated with `validator`"
        }),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn given_global_leaf_then_enclosing_shadow_check_allows_the_module_name() -> Result<(), String> {
    let source = "def leaf(x):\n    return x > 0\n\n\ndef bridge(x):\n    global leaf\n\n    @validator\n    def entry(y):\n        return leaf(y)\n\n    return entry(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    let entry = owners
        .iter()
        .find(|owner| owner.qualified_name == "bridge.entry")
        .ok_or("expected nested `bridge.entry`")?;
    assert!(
        !related_tests::enclosing_function_shadows_bare_name(entry, "leaf", &owners, None),
        "`global leaf` must not count as an enclosing shadow"
    );
    Ok(())
}

#[test]
fn given_a_shadow_only_in_an_unrelated_function_then_enclosing_shadow_check_is_false()
-> Result<(), String> {
    let source = "def leaf(x):\n    return x > 0\n\n\ndef other():\n    def leaf(y):\n        return y > 0\n\n    return leaf(1)\n\n\n@validator\ndef make(x):\n    return leaf(x)\n";
    let owners = extract_owners(Path::new("src/version.py"), source);
    let make = owners
        .iter()
        .find(|owner| owner.name == "make")
        .ok_or("expected module `make`")?;
    assert!(
        !related_tests::enclosing_function_shadows_bare_name(make, "leaf", &owners, None),
        "a shadow in an unrelated function must not suppress limits on the module helper"
    );
    Ok(())
}

/// #19035 (tomli `parse_basic_str`): a caller that binds the helper to a
/// local in either branch and calls the local reaches the helper, as a bare
/// call does. The relation stays reach-only.
const ALIAS_CALL_PY: &str = "def escape(src, pos):\n    if src[pos] == 'n':\n        return pos + 1, '\\n'\n    return pos + 1, src[pos]\n\n\ndef escape_multi(src, pos):\n    return pos + 1, src[pos]\n\n\ndef parse_str(src, multiline):\n    if multiline:\n        parse_escapes = escape_multi\n    else:\n        parse_escapes = escape\n    pos, value = parse_escapes(src, 0)\n    return value\n\n\ndef loads(src):\n    return parse_str(src, False)\n";
const ALIAS_CALL_TEST_PY: &str = "from src.version import loads\n\n\ndef test_loads_newline():\n    assert loads('n') == '\\n'\n";

#[test]
fn given_a_caller_that_calls_the_helper_through_a_local_alias_then_the_test_is_related()
-> Result<(), String> {
    for helper in ["escape", "escape_multi"] {
        assert_eq!(
            helper_relations(ALIAS_CALL_PY, ALIAS_CALL_TEST_PY, helper)?,
            vec!["test_loads_newline via loads as helper_owner_call".to_string()],
            "helper `{helper}`"
        );
    }
    let owners = extract_owners(Path::new("src/version.py"), ALIAS_CALL_PY);
    let tests = extract_tests(Path::new("tests/test_version.py"), ALIAS_CALL_TEST_PY);
    let finding = classify_change(
        Path::new("src/version.py"),
        3,
        "        return pos + 1, '\\n'",
        &owners,
        &tests,
    )
    .ok_or("expected a finding for the changed helper line")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.related_tests[0].oracle_strength,
        OracleStrength::Unknown
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

#[test]
fn given_an_alias_the_caller_never_calls_or_that_names_no_module_function_then_no_edge()
-> Result<(), String> {
    let tests = "from src.version import run\n\n\ndef test_run():\n    assert run(1)\n";
    for (case, caller) in [
        (
            "alias bound but never called",
            "def run(x):\n    check = leaf\n    return check is not None\n",
        ),
        (
            "alias of a parameter",
            "def run(x, leaf=None):\n    check = leaf\n    return check(x)\n",
        ),
        (
            "alias of a name the scope binds",
            "def run(x):\n    leaf = lambda v: v\n    check = leaf\n    return check(x)\n",
        ),
        (
            "call of a nested function's alias",
            "def run(x):\n    def inner():\n        check = leaf\n        return check(x)\n    return x\n",
        ),
    ] {
        let source = format!("def leaf(x):\n    return x > 0\n\n\n{caller}");
        assert!(
            helper_relations(&source, tests, "leaf")?.is_empty(),
            "{case}: {source}"
        );
    }
    // Control: the same caller calling the alias is related.
    let source =
        "def leaf(x):\n    return x > 0\n\n\ndef run(x):\n    check = leaf\n    return check(x)\n";
    assert_eq!(
        helper_relations(source, tests, "leaf")?,
        vec!["test_run via run as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_six_stacked_diamonds_then_the_top_caller_is_related_and_the_walk_is_not_cut()
-> Result<(), String> {
    // Carry-over from the review of #19080: `a{n}` and `b{n}` both call the
    // level below and `m{n}` calls both, so 18 distinct callers sit on many
    // converging paths. A rewrite that expands each path separately would
    // hit the caller cap.
    let mut source = String::from("def leaf(x):\n    return x > 0\n");
    for level in 1..=6 {
        let below = if level == 1 {
            "leaf".to_string()
        } else {
            format!("m{}", level - 1)
        };
        source.push_str(&format!(
            "\n\ndef a{level}(x):\n    return {below}(x)\n\n\ndef b{level}(x):\n    return {below}(x)\n\n\ndef m{level}(x):\n    return a{level}(x) or b{level}(x)\n"
        ));
    }
    let tests = "from src.version import m6\n\n\ndef test_top():\n    assert m6(1)\n";
    assert_eq!(
        helper_relations(&source, tests, "leaf")?,
        vec!["test_top via m6 as helper_owner_call".to_string()]
    );
    let owners = extract_owners(Path::new("src/version.py"), &source);
    let leaf = owners
        .iter()
        .find(|owner| owner.qualified_name == "leaf")
        .ok_or("fixture must parse owner `leaf`")?;
    assert!(!related_tests::helper_caller_chain_cut(leaf, &owners, None));
    assert!(!related_tests::helper_caller_walk_incomplete(leaf, &owners));
    Ok(())
}
