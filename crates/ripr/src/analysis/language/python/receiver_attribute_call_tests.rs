#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for reach through an attribute of a typed receiver (#19633): a
//! method that a function of its module calls as `out.flags.is_(...)`, with
//! `out: Output` and `self.flags = Flags()` in `Output.__init__`, is related
//! reach-only to the tests that reach that function, and never earns an
//! oracle or `exposed`.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

/// tomli's shape: `loads` builds the `Output`, a rule function reads a flag
/// through it.
const PARSER_PY: &str = "class Flags:\n    def is_(self, key):\n        return key > 0\n\n    def other(self, key):\n        return key\n\n\nclass Data:\n    def is_(self, key):\n        return False\n\n\nclass Output:\n    def __init__(self):\n        self.data = Data()\n        self.flags = Flags()\n\n\ndef rule(key, out: Output):\n    if out.flags.is_(key):\n        return 1\n    return 0\n\n\ndef loads(key):\n    out = Output()\n    return rule(key, out)\n";
const LOADS_TEST_PY: &str =
    "from src.parser import loads\n\n\ndef test_loads():\n    assert loads(1) == 1\n";

fn relations(source: &str, tests_source: &str, method: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/parser.py"), source);
    let tests = extract_tests(Path::new("tests/test_parser.py"), tests_source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == method)
        .ok_or_else(|| format!("fixture must parse owner `{method}`"))?;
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

fn finding(source: &str, tests_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/parser.py"), source);
    let tests = extract_tests(Path::new("tests/test_parser.py"), tests_source);
    classify_change(
        Path::new("src/parser.py"),
        3,
        "        return key > 0",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed method line".to_string())
}

#[test]
fn given_a_method_called_through_a_typed_receivers_attribute_then_the_callers_tests_reach_it()
-> Result<(), String> {
    assert_eq!(
        relations(PARSER_PY, LOADS_TEST_PY, "Flags.is_")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    // A test of the function that makes the call is related the same way.
    let rule_test = "from src.parser import Output, rule\n\n\ndef test_rule():\n    assert rule(1, Output()) == 1\n";
    assert_eq!(
        relations(PARSER_PY, rule_test, "Flags.is_")?,
        vec!["test_rule via rule as helper_owner_call".to_string()]
    );

    // Reach only: an exact assertion on the entry point never grades the
    // method.
    let finding = finding(PARSER_PY, LOADS_TEST_PY)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.static_limit_kind, None);
    assert_eq!(finding.related_tests.len(), 1);
    Ok(())
}

#[test]
fn given_the_call_names_another_method_or_class_then_no_edge_is_made() -> Result<(), String> {
    // `Flags.other` is not called, and `Data.is_` is called on no receiver.
    assert_eq!(
        relations(PARSER_PY, LOADS_TEST_PY, "Flags.other")?,
        Vec::<String>::new()
    );
    assert_eq!(
        relations(PARSER_PY, LOADS_TEST_PY, "Data.is_")?,
        Vec::<String>::new()
    );
    // The same method name through the other attribute reaches `Data.is_`,
    // not `Flags.is_`.
    let through_data = PARSER_PY.replace("out.flags.is_(key)", "out.data.is_(key)");
    assert_eq!(
        relations(&through_data, LOADS_TEST_PY, "Flags.is_")?,
        Vec::<String>::new()
    );
    assert_eq!(
        relations(&through_data, LOADS_TEST_PY, "Data.is_")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_the_receivers_class_is_not_determined_then_the_gap_stays() -> Result<(), String> {
    let refused = [
        // No annotation on the parameter.
        PARSER_PY.replace("out: Output", "out"),
        // An annotation that is not a class of the module.
        PARSER_PY.replace("out: Output", "out: Any"),
        // The parameter is rebound in the function.
        PARSER_PY.replace(
            "    if out.flags.is_(key):",
            "    out = make()\n    if out.flags.is_(key):",
        ),
        // The attribute is stored a second time, in another method.
        PARSER_PY.replace(
            "\n\ndef rule(",
            "\n    def reset(self):\n        self.flags = Data()\n\n\ndef rule(",
        ),
        // The attribute is stored a second time, on another receiver.
        PARSER_PY.replace(
            "    out = Output()\n",
            "    out = Output()\n    out.flags = Data()\n",
        ),
        // The attribute holds a value passed in, not a construction.
        PARSER_PY
            .replace("def __init__(self):", "def __init__(self, flags):")
            .replace("self.flags = Flags()", "self.flags = flags"),
        // The attribute is assigned under a condition.
        PARSER_PY.replace(
            "        self.flags = Flags()",
            "        if True:\n            self.flags = Flags()",
        ),
        // The module can write attributes by name.
        PARSER_PY.replace(
            "    out = Output()\n",
            "    out = Output()\n    setattr(out, 'flags', Data())\n",
        ),
        // The method is replaced on the instance.
        PARSER_PY.replace(
            "    out = Output()\n",
            "    out = Output()\n    out.flags.is_ = len\n",
        ),
        // The method is defined twice in its class.
        PARSER_PY.replace(
            "    def other(self, key):\n        return key\n",
            "    def is_(self, key):\n        return True\n",
        ),
        // The method is wrapped by a decorator.
        PARSER_PY.replace(
            "    def is_(self, key):\n        return key > 0",
            "    @cached\n    def is_(self, key):\n        return key > 0",
        ),
        // The constructed class is defined twice.
        format!("{PARSER_PY}\n\nclass Flags:\n    def is_(self, key):\n        return True\n"),
        // The call sits in a nested function the caller may never invoke.
        PARSER_PY.replace(
            "    if out.flags.is_(key):\n        return 1\n    return 0\n",
            "    def later():\n        return out.flags.is_(key)\n    return 0\n",
        ),
    ];
    for source in &refused {
        assert_eq!(
            relations(source, LOADS_TEST_PY, "Flags.is_")?,
            Vec::<String>::new(),
            "{source}"
        );
    }
    let finding = finding(&refused[0], LOADS_TEST_PY)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn given_a_method_reads_its_own_attribute_then_its_tests_reach_the_constructed_class()
-> Result<(), String> {
    let source = PARSER_PY.replace(
        "\n\ndef rule(",
        "\n    def check(self, key):\n        return self.flags.is_(key)\n\n\ndef rule(",
    );
    let tests =
        "from src.parser import Output\n\n\ndef test_check():\n    assert Output().check(1)\n";
    assert_eq!(
        relations(&source, tests, "Flags.is_")?,
        vec!["test_check via Output.check as helper_owner_call".to_string()]
    );
    // A static method has no receiver in its first parameter.
    let static_source = source.replace(
        "    def check(self, key):",
        "    @staticmethod\n    def check(self, key):",
    );
    assert_eq!(
        relations(&static_source, tests, "Flags.is_")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn given_the_calling_function_is_bound_twice_then_the_walk_does_not_go_above_it()
-> Result<(), String> {
    // Which `rule` a call from `loads` runs is not read.
    let source = format!("{PARSER_PY}\n\ndef rule(key, out):\n    return 0\n");
    assert_eq!(
        relations(&source, LOADS_TEST_PY, "Flags.is_")?,
        Vec::<String>::new()
    );
    Ok(())
}
