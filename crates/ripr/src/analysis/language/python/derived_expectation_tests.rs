#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for demoting expectations computed from the code under test.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNERS: &str = "src/m.py";
const TESTS: &str = "tests/test_m.py";
const SOURCE: &str = "def f(x):\n    return x * 3\n\ndef g(x):\n    return f(x)\n\ndef ref(x):\n    return x + x\n\ndef get(x):\n    return f(x)\n\ndef join(x):\n    return f(x)\n";

/// Verdicts with the test file's bindings read by the pass itself, after
/// checking they equal the verdicts read from the bindings the source-fact
/// pass persists for the file (#12515), so every case below covers both.
fn strengths(tests_source: &str) -> Vec<OracleStrength> {
    let parsed = strengths_with(OWNERS, SOURCE, tests_source, None);
    let stored = extract_workspace_source_facts(Path::new(TESTS), tests_source).derived_bindings;
    assert!(stored.is_some(), "a parsing test file records its bindings");
    assert_eq!(
        strengths_with(OWNERS, SOURCE, tests_source, stored.as_ref()),
        parsed,
        "stored bindings decide as a fresh parse: {tests_source}"
    );
    parsed
}

fn strengths_with(
    owners_file: &str,
    owners_source: &str,
    tests_source: &str,
    stored: Option<&derived_expectation::FileBindings>,
) -> Vec<OracleStrength> {
    let owners = extract_owners(Path::new(owners_file), owners_source);
    let mut tests = extract_tests(Path::new(TESTS), tests_source);
    derived_expectation::demote_derived_expectations(
        &mut tests,
        &owners,
        |path| {
            Some(if path == Path::new(TESTS) {
                tests_source
            } else {
                owners_source
            })
        },
        |path| stored.filter(|_| path == Path::new(TESTS)),
    );
    tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .map(|assertion| assertion.oracle_strength.clone())
        .collect()
}

fn unit(body: &str) -> String {
    format!("import unittest\nfrom src.m import f, g, ref\n\nclass T(unittest.TestCase):\n{body}")
}

fn demoted(tests_source: &str) -> bool {
    let found = strengths(tests_source);
    assert_eq!(
        found.len(),
        1,
        "fixture must carry one assertion: {tests_source}"
    );
    found[0] == OracleStrength::Weak
}

fn credited(tests_source: &str) -> bool {
    let found = strengths(tests_source);
    assert_eq!(
        found.len(),
        1,
        "fixture must carry one assertion: {tests_source}"
    );
    found[0] == OracleStrength::Strong
}

#[test]
fn given_an_expectation_bound_from_the_owner_then_it_is_demoted() {
    let shapes = [
        "    def setUp(self):\n        self.expected = f(2)\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n",
        "    expected = f(2)\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n",
        "    def test_a(self):\n        e = f(2)\n        self.assertEqual(f(2), e)\n",
        "    def test_a(self):\n        e = f(2)\n        self.assertEqual(e, f(2))\n",
        "    def setUpClass(cls):\n        cls.expected = f(2)\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n",
    ];
    for shape in shapes {
        assert!(demoted(&unit(shape)), "{shape}");
    }
    let module = "import unittest\nfrom src.m import f\nEXP = f(2)\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(f(2), EXP)\n";
    assert!(demoted(module));
}

#[test]
fn given_an_expectation_rewritten_from_the_owner_then_it_is_demoted() {
    for body in [
        "self.assertEqual(f(2), g(2))",
        "self.assertEqual(g(2), f(2))",
        "self.assertEqual(f(2) - f(2), 0)",
        "self.assertEqual(f(2), f(2) + 0)",
        "self.assertEqual(f(2), f(1) * 2)",
        "self.assertEqual(f(2), int(f'{f(2)}'))",
    ] {
        assert!(
            demoted(&unit(&format!("    def test_a(self):\n        {body}\n"))),
            "{body}"
        );
    }
}

#[test]
fn given_a_pytest_expectation_computed_from_the_owner_then_it_is_demoted() {
    let local =
        "from src.m import f\n\ndef test_a():\n    expected = f(2)\n    assert f(2) == expected\n";
    assert!(demoted(local));
    let forwarded = "from src.m import f, g\n\ndef test_a():\n    assert f(2) == g(2)\n";
    assert!(demoted(forwarded));
}

#[test]
fn given_an_independent_expectation_then_the_credit_stays() {
    for body in [
        "self.assertEqual(f(2), 6)",
        "self.assertEqual(f(2), ref(2))",
        "self.assertEqual(f(2) + f(3), 15)",
    ] {
        assert!(
            credited(&unit(&format!("    def test_a(self):\n        {body}\n"))),
            "{body}"
        );
    }
    let setup = "    def setUp(self):\n        self.expected = 6\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n";
    assert!(credited(&unit(setup)));
    let reference = "from src.m import f, ref\n\ndef test_a():\n    expected = ref(2)\n    assert f(2) == expected\n";
    assert!(credited(reference));
    let literal = "from src.m import f\n\ndef test_a():\n    assert f(2) == 6\n";
    assert!(credited(literal));
}

#[test]
fn given_a_binding_that_names_the_owner_only_in_a_string_then_the_credit_stays() {
    let source = unit(
        "    def setUp(self):\n        self.expected = 'f(2)'\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n",
    );
    assert!(credited(&source));
}

#[test]
fn given_an_unrelated_call_on_each_side_then_the_credit_stays() {
    let source = "from src.m import f\n\ndef test_a():\n    assert str(f(2)) == str(6)\n";
    assert!(credited(source));
}

#[test]
fn given_an_input_both_sides_read_then_the_credit_stays() {
    for source in [
        "from src.m import f, ref\n\ndef test_a():\n    n = ref(2)\n    assert f(n) == n * 2\n",
        "from src.m import f, ref\n\ndef test_a():\n    t = ref(2)\n    assert f(t) == ref(t)\n",
        "from src.m import f, ref\n\ndef test_a():\n    sq = ref(3)\n    assert f(sq) == sq.side ** 2\n",
        "import unittest\nfrom src.m import f, ref\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        n = ref(2)\n        self.assertEqual(f(n), n * 2)\n",
    ] {
        assert!(credited(source), "{source}");
    }
}

#[test]
fn given_a_value_rooted_in_the_other_sides_call_then_it_is_still_demoted() {
    for source in [
        "from src.m import f\n\ndef test_a():\n    e = f(2)\n    assert f(2) == e + 0\n",
        "from src.m import f, g\n\ndef test_a():\n    e = g(2)\n    assert f(2) == e\n",
        "from src.m import f\n\ndef test_a():\n    assert abs(f(2)) == f(2)\n",
    ] {
        assert!(demoted(source), "{source}");
    }
}

#[test]
fn given_a_receiver_of_unknown_type_then_a_same_named_owner_is_not_matched() {
    for source in [
        "from src.m import g\n\ndef test_a():\n    d = {}\n    assert g(2) == d.get('k')\n",
        "from src.m import g\n\ndef test_a():\n    assert g(2) == ''.join(['a'])\n",
        "from src.m import g\n\ndef test_a():\n    assert g(2) == [6].index(6).get(1)\n",
    ] {
        assert!(credited(source), "{source}");
    }
}

#[test]
fn given_an_imported_or_owner_built_receiver_then_the_owner_is_matched() {
    for source in [
        "import src.m as m\n\ndef test_a():\n    assert m.f(2) == m.g(2)\n",
        "from src.m import f\nimport src.m as m\n\ndef test_a():\n    assert f(2) == m.get(2)\n",
    ] {
        assert!(demoted(source), "{source}");
    }
}

#[test]
fn an_imported_forwarder_uses_the_defining_module_of_its_aliased_callee() {
    let actual =
        "def parse(value):\n    return value + 1\ndef local(value):\n    return parse(value)\n";
    let reference = "def parse(value):\n    return 2\ndef local(value):\n    return parse(value)\n";
    for (bridge, want) in [
        (
            "from arrays import parse as read\ndef expected(value):\n    return read(value)\n",
            OracleStrength::Weak,
        ),
        (
            "from reference import parse as read\ndef expected(value):\n    return read(value)\n",
            OracleStrength::Strong,
        ),
        (
            "from arrays import parse as read\ndef expected(value):\n    read = lambda _: 2\n    return read(value)\n",
            OracleStrength::Strong,
        ),
        (
            "from arrays import local as read\ndef expected(value):\n    return read(value)\n",
            OracleStrength::Weak,
        ),
        (
            "from reference import local as read\ndef expected(value):\n    return read(value)\n",
            OracleStrength::Strong,
        ),
        // A call the module does not place may run any definition of the name.
        (
            "import arrays\ndef expected(value):\n    return arrays.parse(value)\n",
            OracleStrength::Weak,
        ),
        (
            "from arrays import *\ndef expected(value):\n    return parse(value)\n",
            OracleStrength::Weak,
        ),
        (
            "def expected(value):\n    from arrays import parse\n    return parse(value)\n",
            OracleStrength::Weak,
        ),
        (
            "import arrays\nfrom reference import parse\ndef expected(value):\n    return arrays.parse(value) or parse(value)\n",
            OracleStrength::Weak,
        ),
        // A wrapper may carry the name of the function it wraps.
        (
            "import arrays\ndef parse(value):\n    return arrays.parse(value)\ndef expected(value):\n    return parse(value)\n",
            OracleStrength::Weak,
        ),
        (
            "def parse(value):\n    return 2\ndef expected(value):\n    return parse(value)\n",
            OracleStrength::Strong,
        ),
    ] {
        let files = [
            (Path::new("arrays.py"), actual),
            (Path::new("reference.py"), reference),
            (Path::new("bridge.py"), bridge),
        ];
        let owners = files
            .iter()
            .flat_map(|(path, src)| extract_owners(path, src))
            .collect::<Vec<_>>();
        for (import, call) in [
            ("from arrays import parse", "parse"),
            ("import arrays as a", "a.parse"),
        ] {
            let source = format!(
                "{import}\nfrom bridge import expected\ndef test_parse():\n    assert {call}(1) == expected(1)\n"
            );
            let mut tests = extract_tests(Path::new(TESTS), &source);
            derived_expectation::demote_derived_expectations(
                &mut tests,
                &owners,
                |path| {
                    if path == Path::new(TESTS) {
                        return Some(source.as_str());
                    }
                    files
                        .iter()
                        .find_map(|(file, src)| (*file == path).then_some(*src))
                },
                |_| None,
            );
            let strengths: Vec<_> = tests
                .iter()
                .flat_map(|test| test.assertions.iter().map(|a| &a.oracle_strength))
                .collect();
            assert_eq!(strengths, [&want], "{bridge}\n{source}");
        }
    }
}

const VER_SOURCE: &str = "class Ver:\n    def __init__(self, text):\n        self._parts = tuple(text.split(\".\"))\n\n    def __hash__(self):\n        return hash(self._parts)\n\n    def __len__(self):\n        return len(self._parts)\n\n    def __str__(self):\n        return \".\".join(self._parts)\n";

/// The one assertion's strength over the `Ver` owners, read both from a
/// fresh parse and from the stored bindings.
fn protocol_strength(tests_source: &str) -> OracleStrength {
    let parsed = strengths_with("src/ver.py", VER_SOURCE, tests_source, None);
    let stored = extract_workspace_source_facts(Path::new(TESTS), tests_source).derived_bindings;
    assert_eq!(
        strengths_with("src/ver.py", VER_SOURCE, tests_source, stored.as_ref()),
        parsed,
        "stored bindings decide as a fresh parse: {tests_source}"
    );
    assert_eq!(
        parsed.len(),
        1,
        "fixture must carry one assertion: {tests_source}"
    );
    parsed[0].clone()
}

/// #17849: `hash(x)` runs `type(x).__hash__`, so a builtin protocol entry on
/// an instance of the owner's class on both sides relates the dunder to
/// itself, and a uniform change to it cancels out.
#[test]
fn given_a_protocol_entry_on_the_owner_class_on_both_sides_then_it_is_demoted() {
    for source in [
        "from src.ver import Ver\n\ndef test_a():\n    v = Ver(\"1.0\")\n    assert hash(v) == hash(Ver(\"1.0\"))\n",
        "from src.ver import Ver\n\ndef test_a():\n    v = Ver(\"1.0\")\n    w = Ver(\"1.0\")\n    assert hash(v) == hash(w)\n",
        "from src.ver import Ver\n\ndef test_a():\n    assert len(Ver(\"1.0\")) == len(Ver(\"2.0\"))\n",
        // Through a binding of the expectation, and through an import alias.
        "from src.ver import Ver\n\ndef test_a():\n    expected = str(Ver(\"1.0\"))\n    v = Ver(\"1.0\")\n    assert str(v) == expected\n",
        "from src.ver import Ver as V\n\ndef test_a():\n    v = V(\"1.0\")\n    assert hash(v) == hash(V(\"1.0\"))\n",
        "import unittest\nfrom src.ver import Ver\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        v = Ver(\"1.0\")\n        self.assertEqual(hash(v), hash(Ver(\"1.0\")))\n",
    ] {
        assert_eq!(protocol_strength(source), OracleStrength::Weak, "{source}");
    }
}

/// The entry relates the sides only when an instance of a class that defines
/// the dunder is placed in the argument on both: a literal, a plain
/// container, a rebound builtin or a method spelled like one keeps the credit.
#[test]
fn given_a_protocol_entry_off_the_owner_class_on_one_side_then_the_credit_stays() {
    for source in [
        "from src.ver import Ver\n\ndef test_a():\n    assert hash(Ver(\"1.0\")) == hash((\"1\", \"0\"))\n",
        "from src.ver import Ver\n\ndef test_a():\n    expected = [\"1\", \"0\"]\n    assert len(Ver(\"1.0\")) == len(expected)\n",
        "from src.ver import Ver\n\ndef test_a():\n    assert len(Ver(\"1.0\")) == 2\n",
        "from src.ver import Ver\n\ndef test_a():\n    assert str(Ver(\"1.0\")) == \"1.0\"\n",
        // `hash` here is the test's own function, not the builtin.
        "from src.ver import Ver\n\ndef hash(value):\n    return 7\n\ndef test_a():\n    v = Ver(\"1.0\")\n    assert hash(v) == hash(Ver(\"1.0\"))\n",
        // A method named like the builtin is not the protocol entry.
        "from src.ver import Ver\n\ndef test_a(tools):\n    v = Ver(\"1.0\")\n    assert tools.hash(v) == tools.hash(Ver(\"1.0\"))\n",
        // The dunder differs on the two sides.
        "from src.ver import Ver\n\ndef test_a():\n    v = Ver(\"1.0\")\n    assert len(v) == hash(Ver(\"1.0\"))\n",
    ] {
        assert_eq!(
            protocol_strength(source),
            OracleStrength::Strong,
            "{source}"
        );
    }
}

/// Literal operands read no name, so a pair with one needs no file bindings
/// (#12515); anything a binding could stand for does.
#[test]
fn only_pairs_of_two_named_operands_need_bindings() {
    use derived_expectation::{needs_bindings, reads_a_name};
    for literal in [
        "5",
        "\"gold\"",
        "[1, 2]",
        "{\"a\": \"b\"}",
        "-3.5",
        "'x' 'y'",
    ] {
        assert!(!reads_a_name(literal), "{literal}");
    }
    for named in [
        "expected",
        "self.expected",
        "f(2)",
        "b\"x\"",
        "None",
        "x + 1",
    ] {
        assert!(reads_a_name(named), "{named}");
    }
    let needs = |source: &str| {
        extract_tests(Path::new(TESTS), source)
            .iter()
            .any(needs_bindings)
    };
    assert!(!needs("def test_a():\n    assert f(2) == 6\n"));
    assert!(needs(
        "def test_a():\n    expected = f(2)\n    assert f(2) == expected\n"
    ));
}

/// Skipping the bindings parse for literal pairs must not change a named pair
/// next to it (#12515): in one file the literal comparison keeps its credit and
/// the comparison against a binding built from the owner is still demoted.
#[test]
fn a_literal_pair_beside_a_named_pair_leaves_each_with_its_own_verdict() {
    let source = unit(
        "    def test_literal(self):\n        self.assertEqual(f(2), 6)\n    def test_named(self):\n        e = f(2)\n        self.assertEqual(f(2), e)\n",
    );
    assert_eq!(
        strengths(&source),
        [OracleStrength::Strong, OracleStrength::Weak]
    );
}

/// Forwarders relate the two sides up to `MAX_FORWARD_DEPTH` calls and no
/// further, in either direction, and a side naming several owners relates
/// through any one of them. Pins the per-owner reach memo to the walk it
/// replaced (one breadth-first walk from each side's whole owner set).
#[test]
fn forwarders_relate_the_sides_within_the_forward_depth_only() {
    let owners_source = "def h0(x):\n    return x\n\ndef h1(x):\n    return h0(x)\n\ndef h2(x):\n    return h1(x)\n\ndef h3(x):\n    return h2(x)\n\ndef h4(x):\n    return h3(x)\n\ndef h5(x):\n    return h4(x)\n\ndef k(x):\n    return x\n";
    let verdict = |tests_source: &str| {
        let strengths = strengths_with(OWNERS, owners_source, tests_source, None);
        assert_eq!(strengths.len(), 1, "one assertion: {tests_source}");
        strengths[0] == OracleStrength::Weak
    };
    let case = |left: &str, right: &str| {
        format!(
            "from src.m import h0, h1, h2, h3, h4, h5, k\n\ndef test_a():\n    assert {left} == {right}\n"
        )
    };
    // Four calls from h4 down to h0: related, from either side.
    assert!(verdict(&case("h0(2)", "h4(2)")));
    assert!(verdict(&case("h4(2)", "h0(2)")));
    // Five calls from h5 down to h0: beyond the depth, the credit stays.
    assert!(!verdict(&case("h0(2)", "h5(2)")));
    assert!(!verdict(&case("h5(2)", "h0(2)")));
    // A side with several owners relates through the one that reaches.
    assert!(verdict(&case("h0(2)", "k(h5(2)) + h1(2)")));
    assert!(!verdict(&case("h0(2)", "k(2) + h5(2)")));
}

/// The pass reads a file's persisted bindings instead of its own parse when
/// they are present: empty stored bindings leave a setUp-bound expectation
/// credited, which only a pass that consulted them can produce.
#[test]
fn persisted_bindings_are_read_in_place_of_a_parse() {
    let source = unit(
        "    def setUp(self):\n        self.expected = f(2)\n    def test_a(self):\n        self.assertEqual(f(2), self.expected)\n",
    );
    assert!(demoted(&source));
    let empty = derived_expectation::FileBindings::default();
    assert_eq!(
        strengths_with(OWNERS, SOURCE, &source, Some(&empty)),
        vec![OracleStrength::Strong]
    );
}

#[test]
fn callable_aliases_and_writes_to_the_observed_dictionary_slot_are_derived() {
    for (setup, expected, derives) in [
        ("d = {}\n    d[0] = f(2)", "d[00]", true),
        (
            "d = {}\n    d['a.b'] = f(2)\n    d['b.c'] = 2",
            "d['b.c']",
            false,
        ),
        (
            "d = {'row': {}}\n    d['row']['a'] = f(2)\n    d['row']['b'] = 2",
            "d['row']['b']",
            false,
        ),
        (
            "d = {'row': {}}\n    d['row']['a'] = f(2)",
            "d['row']['a']",
            true,
        ),
        ("alias = f", "alias(2)", true),
        ("alias = ref", "alias(2)", false),
        ("original = f\n    alias = original", "alias(2)", true),
        ("expected, other = [6], f(2)", "expected", false),
        ("other, expected = [6], f(2)", "expected", true),
        (
            "expected = {}\n    expected['row'] = f(2)",
            "expected[\"row\"]",
            true,
        ),
        (
            "expected = {'other': 6}\n    expected['row'] = f(2)",
            "expected['other']",
            false,
        ),
        (
            "expected = {}\n    expected[key] = f(2)",
            "expected['row']",
            true,
        ),
        ("expected = {}\n    expected[1] = f(2)", "expected[1]", true),
    ] {
        let test = format!(
            "from src.m import f, ref\n\ndef test_a():\n    {setup}\n    assert f(2) == {expected}\n"
        );
        if derives {
            assert!(demoted(&test), "{test}");
        } else {
            assert!(credited(&test), "{test}");
        }
    }
}

/// A helper that compares the function with itself passes on every version of
/// it. The name its statements bind is only in the test as it was read
/// (#21506).
#[test]
fn a_helper_that_compares_a_function_with_itself_is_demoted() {
    let import = "from src.m import f, g, ref\n\n";
    let demotes = [
        "def check(n):\n    first = f(n)\n    assert f(n) == first\n",
        "def check(n):\n    first = f(n)\n    second = f(n)\n    assert first == second\n",
        "def check(n):\n    once = f(n)\n    assert f(once) == once\n",
        "def check(n):\n    want = f(n)\n    assert g(n) == want, want\n",
    ];
    for helper in demotes {
        let tests = format!("{import}{helper}\ndef test_a():\n    check(2)\n");
        assert!(demoted(&tests), "{helper}");
    }
    let method = "class T(unittest.TestCase):\n    def check(self, n):\n        first = f(n)\n        self.assertEqual(f(n), first)\n\n    def test_a(self):\n        self.check(2)\n";
    assert!(demoted(&format!("import unittest\n{import}{method}")));
    let honest = "def check(n, want):\n    first = f(n)\n    assert first == want, first\n";
    let tests = format!("{import}{honest}\ndef test_a():\n    check(2, 6)\n");
    assert!(!demoted(&tests));
}
