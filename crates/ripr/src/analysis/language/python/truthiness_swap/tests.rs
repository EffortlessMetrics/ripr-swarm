#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

#[test]
fn parse_test_reads_only_one_single_operand_test_of_a_bare_name() {
    assert_eq!(parse_test("x is None"), Some(("x".into(), Test::IsNone)));
    assert_eq!(
        parse_test("x is not None"),
        Some(("x".into(), Test::IsNotNone))
    );
    assert_eq!(parse_test("not x"), Some(("x".into(), Test::Falsy)));
    assert_eq!(parse_test("x"), Some(("x".into(), Test::Truthy)));
    // #11890: a `self.<attr>` operand is the tested name, not a compound.
    assert_eq!(
        parse_test("self.port"),
        Some(("self.port".into(), Test::Truthy))
    );
    assert_eq!(
        parse_test("self.port is not None"),
        Some(("self.port".into(), Test::IsNotNone))
    );
    assert_eq!(
        parse_test("not self.port"),
        Some(("self.port".into(), Test::Falsy))
    );
    for compound in [
        "x is None or y",
        "not x.y",
        "not (x)",
        "x == 1",
        "len(x)",
        "not None",
        "True",
        "x is y",
        "self.port != 80",
        "self.port.x",
        "cls.port",
    ] {
        assert_eq!(parse_test(compound), None, "{compound}");
    }
}

#[test]
fn split_boolean_condition_keeps_top_level_and_or_operands() {
    assert_eq!(
        split_boolean_condition("self.port and self.port != 80"),
        Some((vec!["self.port", "self.port != 80"], vec!["and"]))
    );
    assert_eq!(
        split_boolean_condition("self.port is not None and self.port != 80"),
        Some((
            vec!["self.port is not None", "self.port != 80"],
            vec!["and"]
        ))
    );
    assert_eq!(split_boolean_condition("x"), None);
    assert_eq!(
        swapped_operand(
            "self.port and self.port != 80",
            "self.port is not None and self.port != 80"
        ),
        Some(("self.port".into(), Test::Truthy, Test::IsNotNone))
    );
    assert_eq!(
        swapped_operand("x and y", "x is not None and y is not None"),
        None
    );
}

#[test]
fn outside_matches_whole_identifiers_once() {
    assert_eq!(outside("    if x:", "x").as_deref(), Some("if \u{0}:"));
    // `x` inside `max` is not the condition, so the span is still unique.
    assert_eq!(
        outside("    return max(1, 2) if x else 0", "x").as_deref(),
        Some("return max(1, 2) if \u{0} else 0")
    );
    // Two whole occurrences are ambiguous.
    assert_eq!(outside("    return x if x else 0", "x"), None);
    assert_eq!(outside("    return 0", "x"), None);
}

#[test]
fn strip_trailing_comment_ignores_hashes_in_strings() {
    assert_eq!(strip_trailing_comment("if x:  # note"), "if x:");
    assert_eq!(
        strip_trailing_comment("if x == '#':  # note"),
        "if x == '#':"
    );
    assert_eq!(strip_trailing_comment("if x:"), "if x:");
}

#[test]
fn indirect_reach_is_any_mention_other_than_a_direct_call() {
    let names = vec!["pick".to_string()];
    assert!(!mentions_without_call("assert pick(1, 2) == 1", "pick"));
    assert!(!mentions_without_call("assert test_pick(1)", "pick"));
    assert!(mentions_without_call("list(map(pick, a, b))", "pick"));
    assert!(mentions_without_call("alias = pick", "pick"));
    assert!(!calls_unrecognized_callee(
        "def test_pick():\n    assert len(pick(1)) == 1\n    pytest.raises(E)\n    self.assertEqual(pick(1), 1)\n",
        &names,
        false,
        &[]
    ));
    for unknown in [
        "assert w(0) == 3",
        "assert helpers.run(0) == 3",
        "assert self.check(0) == 3",
        "mock.patch('a')",
        "assert str(pick(1)).strip()",
    ] {
        assert!(
            calls_unrecognized_callee(unknown, &names, false, &[]),
            "{unknown}"
        );
    }
}

#[test]
fn plain_read_statements_are_a_closed_allow_list() {
    for read in [
        "return x",
        "if x is None:",
        "elif not x:",
        "while x > 0:",
        "return d if x >= 1 else 0",
        "raise ValueError(x)",
    ] {
        assert!(plain_read_statement(read), "{read}");
    }
    for binding in [
        "(a, x) = d",
        "[a, x] = d",
        "x = 0",
        "if flag: x = 0",
        "return [x for x in d]",
        "with open(p) as x:",
        "return (x := 1)",
        "x) = d",
        "for x in d:",
        "del x",
        "def inner(x):",
        "case x:",
        "import x",
        "return lambda x: x",
        "x <<= 1",
    ] {
        assert!(!plain_read_statement(binding), "{binding}");
    }
    // The changed line is held to the same rule.
    assert!(!plain_read_statement("x = i if not x else x"));
    assert!(plain_read_statement("return i if not x else x"));
    assert!(has_fstring("s = f'{d}'"));
    assert!(has_fstring("print(Rf\"{d}\")"));
    assert!(!has_fstring("s = 'if'") && !has_fstring("buf = b'a'"));
    // A string that is or ends in `f` closes with no f-string (#23015).
    assert!(!has_fstring("pad(\"f\", 0)") && !has_fstring("pad('of f', 0)"));
    assert!(!has_fstring("pad(\"\"\"a 'f' b\"\"\")  # don't f\"x\""));
    assert!(has_fstring("pad(\"f\", f\"{d}\")") && has_fstring("x = 'a' f'{d}'"));
    for (text, name, aliases) in [
        ("\u{ff58} = 0", "x", true),
        ("x = 'a'", "x", false),
        ("\u{e9}tage(None)", "x", false),
        ("\u{e9}tage(None)", "e\u{301}tage", true),
        ("e\u{301}tage(None)", "e\u{301}tage", false),
        ("日付(None)", "日付", false),
        ("\u{fb01}t(None)", "fit", true),
    ] {
        assert_eq!(unicode_name_may_alias(text, name), aliases, "{text} {name}");
    }
    assert!(calls_through_a_result("RUNNERS[0](0)"));
    assert!(calls_through_a_result("make()(0)"));
    assert!(!calls_through_a_result("assert pick(1)[0] == 1"));
    let names = vec!["pick".to_string()];
    // A function owner accepts only a recognized name; a method owner
    // accepts any receiver.
    assert!(calls_unrecognized_callee(
        "m.pick(0, 3)",
        &names,
        false,
        &[]
    ));
    assert!(!calls_unrecognized_callee(
        "m.pick(0, 3)",
        &names,
        true,
        &[]
    ));
    assert!(has_fstring("f\"{pick(0, 3)}\""));
    assert!(calls_unrecognized_callee(
        "assert_pick(0, 3)",
        &names,
        false,
        &[]
    ));
    assert!(calls_unrecognized_callee(
        "self.assertHelper(0)",
        &names,
        false,
        &[]
    ));
    assert!(!calls_unrecognized_callee(
        "self.assertEqual(pick(1), 1)",
        &names,
        false,
        &[]
    ));
    assert!(!calls_unrecognized_callee(
        "assert Addr(\"h\").authority() == \"h\"",
        &["authority".to_string()],
        true,
        &["Addr"]
    ));
    assert!(has_assignment("x <<= 1"));
    assert!(!has_assignment("a >= b and c <= d != e == f"));
}

#[test]
fn parameter_only_read_refuses_every_alias_or_rebind_of_the_parameter() {
    let changed = "    return 1 if not x else 2";
    let owner_for = |lines: usize| {
        let mut owner = super::super::static_limits::tests::owner_with(&[], Vec::new());
        owner.start_line = 1;
        owner.end_line = lines;
        owner
    };
    let check = |body: &str| {
        let source = format!("def f(x):\n{body}\n{changed}\n");
        let owner = owner_for(source.lines().count());
        parameter_only_read(&source, &owner, "x", changed)
    };
    // Positive control: a plain read elsewhere in the body is accepted.
    assert!(check("    if x is None:\n        pass"));
    for shape in [
        "    y = x",
        "    y = [x]",
        "    x = x or 1",
        "    x = other",
        "    x: int = x",
        "    for x in range(3):",
        "    with ctx() as x:",
        "    del x",
        "    global x",
        "    nonlocal x",
        "    a, x = pair",
        "    (a, x) = pair",
        "    x += 1",
        "    x",
        "    other = lambda: x",
        "    if (y := x):",
    ] {
        assert!(!check(shape), "{shape}");
    }
}

#[test]
fn read_input_reads_only_plain_scalar_literals() {
    assert_eq!(read_input("None"), Some(Input::None));
    assert_eq!(read_input("5"), Some(Input::Truthy));
    assert_eq!(read_input("0"), Some(Input::Falsy));
    assert_eq!(read_input("0.0"), Some(Input::Falsy));
    assert_eq!(read_input("''"), Some(Input::Falsy));
    assert_eq!(read_input("\"a\""), Some(Input::Truthy));
    assert_eq!(read_input("False"), Some(Input::Falsy));
    for unread in ["[]", "x", "\"\"\"a\"\"\"", "'a\\n'", "1.2.3", "-", "f'{a}'"] {
        assert_eq!(read_input(unread), None, "{unread}");
    }
}

#[test]
fn tests_disagree_only_where_the_swap_changes_the_branch() {
    // `x is None` -> `not x` differ on a falsy non-None value alone.
    assert_eq!(
        distinguishing_example("x", Test::IsNone, Test::Falsy),
        Some("x == 0".to_string())
    );
    for input in [Input::None, Input::Truthy] {
        assert_eq!(Test::IsNone.holds(input), Test::Falsy.holds(input));
    }
    // `x` -> `not x` inverts every input.
    assert_eq!(
        distinguishing_example("x", Test::Truthy, Test::Falsy),
        Some("x == 0".to_string())
    );
    // `x is None` -> `x` agree on a falsy non-None value only.
    assert_eq!(
        distinguishing_example("x", Test::IsNone, Test::Truthy),
        Some("x is None".to_string())
    );
    assert_eq!(
        Test::IsNone.holds(Input::Falsy),
        Test::Truthy.holds(Input::Falsy)
    );
}

use super::super::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

fn classify_swap(
    source: &str,
    old_line: &str,
    new_line: &str,
    tests: &str,
    file: &str,
    test_file: &str,
) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|line| line == new_line)
        .map(|index| index + 1)
        .ok_or_else(|| format!("no new line in source: {new_line}"))?;
    let owners = extract_owners(Path::new(file), source);
    let extracted = extract_tests(Path::new(test_file), tests);
    classify_change_with_source(
        Path::new(file),
        line,
        new_line,
        Some(old_line),
        &owners,
        &extracted,
        Some(source),
    )
    .ok_or_else(|| "swap must produce a finding".to_string())
}

const ADDR_OLD: &str = "        if self.port and self.port != 80:";
const ADDR_NEW: &str = "        if self.port is not None and self.port != 80:";
const ADDR_SOURCE: &str = concat!(
    "class Addr:\n",
    "    def __init__(self, host, port=None):\n",
    "        self.host = host\n",
    "        self.port = port\n",
    "\n",
    "    def authority(self):\n",
    "        out = self.host\n",
    "        if self.port is not None and self.port != 80:\n",
    "            out += \":\" + str(self.port)\n",
    "        return out\n",
);
const ADDR_TESTS: &str = concat!(
    "from src.addr import Addr\n",
    "\n",
    "def test_authority():\n",
    "    assert Addr(\"example.com\").authority() == \"example.com\"\n",
    "    assert Addr(\"example.com\", 8080).authority() == \"example.com:8080\"\n",
);

fn addr_finding(source: &str, tests: &str) -> Result<Finding, String> {
    classify_swap(
        source,
        ADDR_OLD,
        ADDR_NEW,
        tests,
        "src/addr.py",
        "tests/test_addr.py",
    )
}

fn discriminator_names_self_port_zero(finding: &Finding) -> bool {
    finding
        .activation
        .missing_discriminators
        .iter()
        .any(|fact| fact.value == "self.port == 0" || fact.value == "self.port = 0")
        || finding
            .evidence
            .iter()
            .any(|line| line.contains("`self.port == 0`") || line.contains("`self.port = 0`"))
        || finding
            .missing
            .iter()
            .any(|line| line.contains("`self.port == 0`") || line.contains("`self.port = 0`"))
}

// #11890: ports None/8080 agree under `self.port` and `self.port is not None`.
#[test]
fn self_attr_compound_truthiness_swap_with_constructor_literals_is_weakly_exposed()
-> Result<(), String> {
    let finding = addr_finding(ADDR_SOURCE, ADDR_TESTS)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        discriminator_names_self_port_zero(&finding),
        "expected a falsy-value discriminator naming self.port = 0, got {finding:?}"
    );
    Ok(())
}

// #11890: Addr("h", 0) is the first input that separates the two tests.
#[test]
fn self_attr_compound_truthiness_swap_stays_exposed_on_a_falsy_constructor_argument()
-> Result<(), String> {
    let tests = concat!(
        "from src.addr import Addr\n",
        "\n",
        "def test_authority():\n",
        "    assert Addr(\"h\", 0).authority() == \"h:0\"\n",
    );
    let finding = addr_finding(ADDR_SOURCE, tests)?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// #11890: a later write to self.port makes the constructor value unreadable.
#[test]
fn self_attr_compound_truthiness_swap_stays_exposed_when_the_attr_is_rewritten()
-> Result<(), String> {
    let source = concat!(
        "class Addr:\n",
        "    def __init__(self, host, port=None):\n",
        "        self.host = host\n",
        "        self.port = port\n",
        "\n",
        "    def reset(self):\n",
        "        self.port = 0\n",
        "\n",
        "    def authority(self):\n",
        "        out = self.host\n",
        "        if self.port is not None and self.port != 80:\n",
        "            out += \":\" + str(self.port)\n",
        "        return out\n",
    );
    let finding = addr_finding(source, ADDR_TESTS)?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn self_attr_swap_refuses_dynamic_writes_in_the_class() -> Result<(), String> {
    let tests = ADDR_TESTS.lines().take(4).collect::<Vec<_>>().join("\n");
    for statement in [
        "setattr(self, 'port', 0)",
        "key = 'port'\n        setattr(self, key, 0)",
        "object.__setattr__(self, 'port', 0)",
        "self.__dict__['port'] = 0",
        "key = 'port'\n        self.__dict__[key] = 0",
        "state = self.__dict__\n        state['port'] = 0",
        "state: dict = vars(self)\n        state.update(port=0)",
        "vars(self).update({'port': 0})",
        "vars(self).update(port=0)",
        "self.__dict__ = {'port': 0}",
        "dict.update(vars(self), port=0)",
        "del self.__dict__['port']",
    ] {
        for source in [
            ADDR_SOURCE.replace("self.port = port", &format!("self.port = port\n        {statement}")),
            ADDR_SOURCE.replace("out = self.host", &format!("{statement}\n        out = self.host")),
            ADDR_SOURCE.replace("self.port = port", &format!("self.port = port\n        self.reset()\n\n    def reset(self):\n        {statement}")),
        ] {
            let finding = addr_finding(&source, &tests)?;
            assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{source}");
            assert!(!discriminator_names_self_port_zero(&finding), "{source}");
        }
    }
    Ok(())
}

#[test]
fn self_attr_swap_keeps_reads_and_writes_to_other_fields() -> Result<(), String> {
    for statement in [
        "setattr(self, 'other', 0)",
        "self.__dict__['other'] = 0",
        "seen = self.__dict__['port']",
        "seen = vars(self).get('port')",
        "vars(self).update(other=0)",
        "vars(self).update({'other': 0})",
    ] {
        let source = ADDR_SOURCE.replace(
            "self.port = port",
            &format!("self.port = port\n        {statement}"),
        );
        let finding = addr_finding(&source, ADDR_TESTS)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{statement}");
        assert!(discriminator_names_self_port_zero(&finding), "{statement}");
    }
    Ok(())
}

#[test]
fn operator_namespace_mutations_withhold_only_possible_port_writes() -> Result<(), String> {
    let default_only = ADDR_TESTS.lines().take(4).collect::<Vec<_>>().join("\n");
    for (statement, writes_port) in [
        ("operator.setitem(self.__dict__, 'port', 0)", true),
        ("operator.setitem(vars(self), 'port', 0)", true),
        ("operator.__setitem__(vars(self), 'port', 0)", true),
        (
            "key = 'port'\n        operator.setitem(vars(self), key, 0)",
            true,
        ),
        ("operator.delitem(self.__dict__, 'port')", true),
        ("operator.__delitem__(vars(self), 'port')", true),
        ("operator.ior(vars(self), {'port': 0})", true),
        ("operator.__ior__(self.__dict__, {'port': 0})", true),
        ("operator.setitem(self.__dict__, 'other', 0)", false),
        (
            "self.other = 1\n        operator.delitem(vars(self), 'other')",
            false,
        ),
        ("operator.ior(vars(self), {'other': 0})", false),
        ("seen = operator.getitem(vars(self), 'port')", false),
        ("seen = operator.getitem(self.__dict__, 'port')", false),
        ("operator.setitem(vars(self).copy(), 'port', 0)", false),
        ("operator.setitem({}, 'port', 0)", false),
    ] {
        // Deleting the instance value reveals the class default of zero.
        let source = format!("import operator\n\n\n{ADDR_SOURCE}")
            .replace("class Addr:", "class Addr:\n    port = 0")
            .replace(
                "self.port = port",
                &format!("self.port = port\n        {statement}"),
            );
        let tests = if writes_port {
            &default_only
        } else {
            ADDR_TESTS
        };
        let finding = addr_finding(&source, tests)?;
        assert_eq!(
            finding.class == ExposureClass::WeaklyExposed,
            !writes_port,
            "{statement}"
        );
        assert_eq!(
            discriminator_names_self_port_zero(&finding),
            !writes_port,
            "{statement}"
        );
    }
    Ok(())
}

// Two swapped operands are not a single-test swap (#11890); the whole-condition
// reading (#20393) finds that both calls give either condition one result.
#[test]
fn two_swapped_operands_no_call_separates_are_weakly_exposed() -> Result<(), String> {
    let source = concat!(
        "def pick(x, y, d):\n",
        "    if x is not None and y is not None:\n",
        "        return x\n",
        "    return d\n",
    );
    let tests = concat!(
        "from src.lib import pick\n",
        "\n",
        "def test_pick():\n",
        "    assert pick(None, 1, 3) == 3\n",
        "    assert pick(5, 1, 3) == 5\n",
    );
    let finding = classify_swap(
        source,
        "    if x and y:",
        "    if x is not None and y is not None:",
        tests,
        "src/lib.py",
        "tests/test_lib.py",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// #11890 step (a): a bare-parameter compound with one swapped operand demotes.
#[test]
fn bare_parameter_compound_truthiness_swap_with_unseparated_calls_is_weakly_exposed()
-> Result<(), String> {
    let source = concat!(
        "def pick(x, d):\n",
        "    if x is not None and x != 80:\n",
        "        return x\n",
        "    return d\n",
    );
    let tests = concat!(
        "from src.lib import pick\n",
        "\n",
        "def test_pick():\n",
        "    assert pick(None, 3) == 3\n",
        "    assert pick(8080, 3) == 8080\n",
    );
    let finding = classify_swap(
        source,
        "    if x and x != 80:",
        "    if x is not None and x != 80:",
        tests,
        "src/lib.py",
        "tests/test_lib.py",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// Keyword names must match `__init__`; an extra name is an unreadable
// construction and must not demote (#11890 fail-open).
#[test]
fn self_attr_compound_truthiness_swap_stays_exposed_on_an_unknown_constructor_keyword()
-> Result<(), String> {
    let tests = concat!(
        "from src.addr import Addr\n",
        "\n",
        "def test_authority():\n",
        "    assert Addr(\"h\", extra=1).authority() == \"h\"\n",
        "    assert Addr(\"h\", 8080).authority() == \"h:8080\"\n",
    );
    let finding = addr_finding(ADDR_SOURCE, tests)?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// A missing required constructor argument is unreadable even when the
// wanted parameter is a keyword literal.
#[test]
fn self_attr_compound_truthiness_swap_stays_exposed_when_a_required_constructor_arg_is_missing()
-> Result<(), String> {
    let tests = concat!(
        "from src.addr import Addr\n",
        "\n",
        "def test_authority():\n",
        "    assert Addr(port=8080).authority() == \":8080\"\n",
    );
    let finding = addr_finding(ADDR_SOURCE, tests)?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

// Keyword order is readable when every `__init__` parameter is bound
// exactly once, including an omitted default.
#[test]
fn self_attr_compound_keyword_constructor_literals_are_weakly_exposed() -> Result<(), String> {
    let tests = concat!(
        "from src.addr import Addr\n",
        "\n",
        "def test_authority():\n",
        "    assert Addr(port=8080, host=\"h\").authority() == \"h:8080\"\n",
        "    assert Addr(host=\"example.com\").authority() == \"example.com\"\n",
    );
    let finding = addr_finding(ADDR_SOURCE, tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        discriminator_names_self_port_zero(&finding),
        "expected a falsy-value discriminator naming self.port = 0, got {finding:?}"
    );
    Ok(())
}
