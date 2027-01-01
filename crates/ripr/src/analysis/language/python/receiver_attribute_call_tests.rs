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
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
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
        assert_ne!(source, PARSER_PY, "the fixture edit must apply");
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
fn given_a_shadowed_receiver_or_an_open_class_then_no_edge_is_made() -> Result<(), String> {
    let refused = [
        // A comprehension target reuses the receiver's name.
        PARSER_PY.replace(
            "    if out.flags.is_(key):\n        return 1\n    return 0\n",
            "    return [out.flags.is_(key) for out in key]\n",
        ),
        // A lambda parameter reuses it.
        PARSER_PY.replace(
            "    if out.flags.is_(key):\n        return 1\n    return 0\n",
            "    return (lambda out: out.flags.is_(key))\n",
        ),
        // The receiver's class has a base, which may define the attribute.
        PARSER_PY.replace("class Output:", "class Output(Data):"),
        // The constructed class has a base.
        PARSER_PY.replace("class Flags:", "class Flags(Base):"),
        // A class of the module subclasses the receiver's class.
        format!("{PARSER_PY}\n\nclass Wide(Output):\n    flags = None\n"),
        // The receiver's class hooks attribute access.
        PARSER_PY.replace(
            "class Output:\n",
            "class Output:\n    def __getattr__(self, name):\n        return None\n\n",
        ),
        // The module writes attributes through `object.__setattr__`.
        PARSER_PY.replace(
            "    out = Output()\n",
            "    out = Output()\n    object.__setattr__(out, 'flags', Data())\n",
        ),
        // The receiver's class is bound to a second name and subclassed
        // through it.
        format!("{PARSER_PY}\n\nBase = Output\n\n\nclass Child(Base):\n    flags = None\n"),
        // The same through an annotated assignment.
        format!("{PARSER_PY}\n\nBase: type = Output\n\n\nclass Child(Base):\n    flags = None\n"),
        // The receiver's `__init__` is replaced after the class is written.
        format!("{PARSER_PY}\n\ndef patched(self):\n    return None\n\n\nOutput.__init__ = patched\n"),
        // The call is written in a lambda the function only returns.
        PARSER_PY.replace(
            "    if out.flags.is_(key):\n        return 1\n    return 0\n",
            "    return lambda: out.flags.is_(key)\n",
        ),
        // The call is written in a generator nothing here consumes.
        PARSER_PY.replace(
            "    if out.flags.is_(key):\n        return 1\n    return 0\n",
            "    return (out.flags.is_(item) for item in key)\n",
        ),
        // A walrus in a lambda's default rebinds the receiver where the
        // lambda is written.
        PARSER_PY.replace(
            "    if out.flags.is_(key):",
            "    later = lambda unused=(out := make()): None\n    if out.flags.is_(key):",
        ),
        // The module swaps an object's class.
        PARSER_PY.replace(
            "    out = Output()\n",
            "    out = Output()\n    out.__class__ = Data\n",
        ),
        // A nested function declares the receiver nonlocal and rebinds it
        // with a walrus.
        PARSER_PY.replace(
            "    if out.flags.is_(key):",
            "    def swap():\n        nonlocal out\n        (out := make())\n    swap()\n    if out.flags.is_(key):",
        ),
    ];
    for source in &refused {
        assert_ne!(source, PARSER_PY, "the fixture edit must apply");
        assert_eq!(
            relations(source, LOADS_TEST_PY, "Flags.is_")?,
            Vec::<String>::new(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn given_a_receiver_the_function_constructs_itself_then_the_edge_is_made() -> Result<(), String> {
    // tomli's `loads` builds the `Output` and calls `out.flags.finalize_pending()`.
    let source = PARSER_PY.replace(
        "    out = Output()\n    return rule(key, out)\n",
        "    out = Output()\n    return out.flags.other(key)\n",
    );
    assert_ne!(source, PARSER_PY);
    assert_eq!(
        relations(&source, LOADS_TEST_PY, "Flags.other")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    let refused = [
        // The local is bound a second time.
        source.replace(
            "    out = Output()\n",
            "    out = Output()\n    if key:\n        out = make()\n",
        ),
        // The construction is conditional.
        source.replace(
            "    out = Output()\n",
            "    if key:\n        out = Output()\n",
        ),
        // The value is not a direct construction of a class of the module.
        source.replace("    out = Output()\n", "    out = make(Output)\n"),
        // The class name is a parameter of the function.
        source.replace("def loads(key):", "def loads(key, Output):"),
        // The name is the module's global, which a call may rebind.
        source.replace(
            "    out = Output()\n",
            "    global out\n    out = Output()\n",
        ),
        // A nested function declares the local nonlocal.
        source.replace(
            "    out = Output()\n",
            "    out = Output()\n    def swap():\n        nonlocal out\n        (out := make())\n    swap()\n",
        ),
        // The declaration sits deep in the nested function.
        source.replace(
            "    out = Output()\n",
            "    out = Output()\n    def swap():\n        try:\n            with make():\n                nonlocal out\n                (out := make())\n        finally:\n            pass\n    swap()\n",
        ),
        // A lambda parameter reuses the local's name.
        source.replace(
            "    return out.flags.other(key)\n",
            "    return (lambda out: out.flags.other(key))\n",
        ),
        // The call is written before the statement that constructs the local.
        source.replace(
            "    out = Output()\n    return out.flags.other(key)\n",
            "    try:\n        return out.flags.other(key)\n    except UnboundLocalError:\n        pass\n    out = Output()\n    return 0\n",
        ),
        // A `with` target binds the local a second time.
        source.replace(
            "    out = Output()\n",
            "    out = Output()\n    with make() as out:\n        pass\n",
        ),
    ];
    for refused in &refused {
        assert_ne!(refused, &source, "the fixture edit must apply");
        assert_eq!(
            relations(refused, LOADS_TEST_PY, "Flags.other")?,
            Vec::<String>::new(),
            "{refused}"
        );
    }
    Ok(())
}

#[test]
fn given_a_string_or_keyword_only_annotation_then_the_edge_is_made() -> Result<(), String> {
    for signature in [
        "def rule(key, out: \"Output\"):",
        "def rule(key, *, out: Output):",
    ] {
        let source = PARSER_PY
            .replace("def rule(key, out: Output):", signature)
            .replace("rule(key, out)", "rule(key, out=out)");
        assert_ne!(source, PARSER_PY);
        assert_eq!(
            relations(&source, LOADS_TEST_PY, "Flags.is_")?,
            vec!["test_loads via loads as helper_owner_call".to_string()],
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn given_a_methods_annotation_names_a_class_of_its_own_class_scope_then_no_edge_is_made()
-> Result<(), String> {
    // In `Holder.rule` the annotation `Output` is `Holder.Output`, read in
    // the class scope before the module's.
    let method = "\n\nclass Holder:\n    def rule(self, key, out: Output):\n        return out.flags.is_(key)\n";
    let owners = |source: &str| extract_owners(Path::new("src/parser.py"), source);
    let callees = |owners: &[PythonOwner]| {
        owners
            .iter()
            .find(|owner| owner.qualified_name == "Holder.rule")
            .map(|owner| owner.class_facts.receiver_method_callees.clone())
    };
    let module_scope = format!("{PARSER_PY}{method}");
    assert_eq!(
        callees(&owners(&module_scope)),
        Some(vec!["Flags.is_".to_string()])
    );
    let class_scope = format!(
        "{PARSER_PY}\n\nclass Holder:\n    Output = Data\n\n    def rule(self, key, out: Output):\n        return out.flags.is_(key)\n"
    );
    assert_eq!(callees(&owners(&class_scope)), Some(Vec::new()));
    Ok(())
}

#[test]
fn given_a_caller_two_calls_up_then_the_evidence_names_the_function_between() -> Result<(), String>
{
    let owners = extract_owners(Path::new("src/parser.py"), PARSER_PY);
    let tests = extract_tests(Path::new("tests/test_parser.py"), LOADS_TEST_PY);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Flags.is_")
        .ok_or_else(|| "fixture must parse `Flags.is_`".to_string())?;
    let found = related_tests::helper_owner_call_candidates(owner, &owners, &tests);
    let via: Vec<(&str, &[String])> = found
        .iter()
        .map(|helper| (helper.caller.as_str(), helper.via.as_slice()))
        .collect();
    assert_eq!(via, vec![("loads", ["rule".to_string()].as_slice())]);
    assert!(!related_tests::helper_caller_walk_incomplete(
        owner, &owners
    ));
    Ok(())
}

#[test]
fn given_a_method_makes_the_call_then_it_is_no_caller_and_the_walk_is_incomplete()
-> Result<(), String> {
    // A test's `x.check(...)` is matched on the method name alone, so a
    // method is not taken as a caller; the path through it stays unread.
    let source = PARSER_PY.replace(
        "\n\ndef rule(key, out: Output):\n    if out.flags.is_(key):\n        return 1\n    return 0\n",
        "\n    def check(self, key):\n        return self.flags.is_(key)\n\n\ndef rule(key, out):\n    return 0\n",
    );
    assert_ne!(source, PARSER_PY);
    let tests_source =
        "from src.parser import Output\n\n\ndef test_check():\n    assert Output().check(1)\n";
    assert_eq!(
        relations(&source, tests_source, "Flags.is_")?,
        Vec::<String>::new()
    );
    let owners = extract_owners(Path::new("src/parser.py"), &source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Flags.is_")
        .ok_or_else(|| "fixture must parse `Flags.is_`".to_string())?;
    assert!(related_tests::helper_caller_walk_incomplete(owner, &owners));
    // The parse shows that call site, so the method is not read as having no
    // test path: the limit names the method ripr did not follow, and not the
    // depth and width bounds, which were not reached.
    let unread = finding(&source, tests_source)?;
    assert_eq!(unread.class, ExposureClass::StaticUnknown, "{unread:?}");
    assert_eq!(
        unread.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(unread.related_tests.is_empty());
    let missing = unread.missing.join("\n");
    assert!(missing.contains("the method `Output.check`"), "{missing}");
    assert!(!missing.contains("calls deep"), "{missing}");
    // #19639: the reach stage reads unknown, not "0 related tests".
    let reach = &unread.ripr.reach;
    assert_eq!(reach.state, crate::domain::StageState::Unknown, "{reach:?}");
    assert!(
        reach.summary.contains("test reach is not established"),
        "{reach:?}"
    );

    // A static method has no receiver in its first parameter: nothing is
    // recorded, so nothing is left unread.
    let static_source = source.replace(
        "    def check(self, key):",
        "    @staticmethod\n    def check(self, key):",
    );
    let owners = extract_owners(Path::new("src/parser.py"), &static_source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Flags.is_")
        .ok_or_else(|| "fixture must parse `Flags.is_`".to_string())?;
    assert!(!related_tests::helper_caller_walk_incomplete(
        owner, &owners
    ));
    let silent = finding(&static_source, tests_source)?;
    assert_eq!(silent.class, ExposureClass::NoStaticPath);
    assert_eq!(silent.static_limit_kind, None);
    assert_eq!(silent.ripr.reach.state, crate::domain::StageState::No);
    Ok(())
}

#[test]
fn given_a_list_comprehension_makes_the_call_then_the_edge_is_made() -> Result<(), String> {
    // A list comprehension runs where it is written, unlike a generator.
    let source = PARSER_PY.replace(
        "    if out.flags.is_(key):\n        return 1\n    return 0\n",
        "    return [out.flags.is_(item) for item in key]\n",
    );
    assert_ne!(source, PARSER_PY);
    assert_eq!(
        relations(&source, LOADS_TEST_PY, "Flags.is_")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_method_calls_the_calling_function_then_it_is_left_unfollowed() -> Result<(), String> {
    // `Wrapper.wrap` bare-calls `rule`. A test's `x.wrap(...)` is matched on
    // the method name alone, on any class, so it is no caller here either.
    let source = format!(
        "{PARSER_PY}\n\nclass Wrapper:\n    def wrap(self, key):\n        return rule(key, Output())\n"
    );
    let tests_source =
        "from src.parser import Rival\n\n\ndef test_wrap():\n    assert Rival().wrap(1)\n";
    assert_eq!(
        relations(&source, tests_source, "Flags.is_")?,
        Vec::<String>::new()
    );
    let unread = finding(&source, tests_source)?;
    assert_eq!(unread.class, ExposureClass::StaticUnknown, "{unread:?}");
    assert_eq!(
        unread.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    let missing = unread.missing.join("\n");
    assert!(missing.contains("the method `Wrapper.wrap`"), "{missing}");
    // The function path beside it is still followed.
    assert_eq!(
        relations(&source, LOADS_TEST_PY, "Flags.is_")?,
        vec!["test_loads via loads as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_the_calling_function_is_bound_twice_then_no_edge_is_made() -> Result<(), String> {
    // Which `rule` a call from `loads` runs is not read.
    let source = format!("{PARSER_PY}\n\ndef rule(key, out):\n    return 0\n");
    assert_eq!(
        relations(&source, LOADS_TEST_PY, "Flags.is_")?,
        Vec::<String>::new()
    );
    Ok(())
}

// #11914 click shape: wrap_text builds a local TextWrapper and calls indent_only.
const WRAP_TEXT_PY: &str = "class TextWrapper:\n    def indent_only(self, text):\n        return text\n\n\ndef wrap_text(text):\n    wrapper = TextWrapper()\n    return wrapper.indent_only(text)\n";
const WRAP_TEXT_TEST_PY: &str = "from src.formatting import wrap_text\n\n\ndef test_wrap():\n    assert wrap_text(\"hi\") == \"hi\"\n";

#[test]
fn given_a_local_receiver_method_call_then_tests_through_the_wrapper_reach_it() -> Result<(), String>
{
    assert_eq!(
        relations(WRAP_TEXT_PY, WRAP_TEXT_TEST_PY, "TextWrapper.indent_only")?,
        vec!["test_wrap via wrap_text as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_cross_module_wrapper_then_tests_through_it_reach_the_method() -> Result<(), String> {
    let textwrap = "class TextWrapper:\n    def indent_only(self, text):\n        return text\n";
    let formatting = "from click_fmt.textwrap import TextWrapper\n\n\ndef wrap_text(text):\n    wrapper = TextWrapper()\n    return wrapper.indent_only(text)\n";
    let tests = "from click_fmt.formatting import wrap_text\n\n\ndef test_wrap():\n    assert wrap_text(\"hi\") == \"hi\"\n";
    let mut owners = extract_owners(Path::new("click_fmt/textwrap.py"), textwrap);
    owners.extend(extract_owners(
        Path::new("click_fmt/formatting.py"),
        formatting,
    ));
    let parsed_tests = extract_tests(Path::new("tests/test_formatting.py"), tests);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "TextWrapper.indent_only")
        .ok_or_else(|| "fixture must parse `TextWrapper.indent_only`".to_string())?;
    let found = related_tests::helper_owner_call_candidates(owner, &owners, &parsed_tests);
    let relations: Vec<String> = found
        .iter()
        .map(|helper| {
            format!(
                "{} via {} as {}",
                helper.candidate.test.name,
                helper.caller,
                helper.candidate.relation.as_str()
            )
        })
        .collect();
    assert_eq!(
        relations,
        vec![
            "test_wrap via wrap_text (click_fmt/formatting.py) as cross_module_caller_call"
                .to_string()
        ]
    );
    let finding = classify_change(
        Path::new("click_fmt/textwrap.py"),
        2,
        "        return text",
        &owners,
        &parsed_tests,
    )
    .ok_or_else(|| "expected a finding for the changed method line".to_string())?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    Ok(())
}

#[test]
fn given_an_unrelated_class_method_then_no_false_credit_for_textwrapper_indent_only()
-> Result<(), String> {
    let source = format!(
        "{WRAP_TEXT_PY}\n\nclass Other:\n    def indent_only(self, text):\n        return \"wrong\"\n\n\ndef call_other(text):\n    other = Other()\n    return other.indent_only(text)\n"
    );
    let tests = "from src.formatting import call_other\n\n\ndef test_other():\n    assert call_other(\"hi\") == \"wrong\"\n";
    assert_eq!(
        relations(&source, tests, "TextWrapper.indent_only")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn given_a_relative_import_wrapper_then_tests_reach_the_method() -> Result<(), String> {
    let textwrap = "class TextWrapper:\n    def indent_only(self, text):\n        return text\n";
    let formatting = "from ._textwrap import TextWrapper\n\n\ndef wrap_text(text):\n    wrapper = TextWrapper()\n    return wrapper.indent_only(text)\n";
    let tests = "from click_fmt.formatting import wrap_text\n\n\ndef test_wrap():\n    assert wrap_text(\"hi\") == \"hi\"\n";
    let mut owners = extract_owners(Path::new("click_fmt/_textwrap.py"), textwrap);
    owners.extend(extract_owners(
        Path::new("click_fmt/formatting.py"),
        formatting,
    ));
    let parsed_tests = extract_tests(Path::new("tests/test_formatting.py"), tests);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "TextWrapper.indent_only")
        .ok_or_else(|| "fixture must parse `TextWrapper.indent_only`".to_string())?;
    let found = related_tests::helper_owner_call_candidates(owner, &owners, &parsed_tests);
    let relations: Vec<String> = found
        .iter()
        .map(|helper| {
            format!(
                "{} via {} as {}",
                helper.candidate.test.name,
                helper.caller,
                helper.candidate.relation.as_str()
            )
        })
        .collect();
    assert_eq!(
        relations,
        vec![
            "test_wrap via wrap_text (click_fmt/formatting.py) as cross_module_caller_call"
                .to_string()
        ]
    );
    Ok(())
}

#[test]
fn given_a_stdlib_textwrapper_import_then_click_owner_stays_unrelated() -> Result<(), String> {
    let textwrap = "class TextWrapper:\n    def indent_only(self, text):\n        return text\n";
    let other = "from textwrap import TextWrapper\n\n\ndef wrap_text(text):\n    wrapper = TextWrapper()\n    return wrapper.indent_only(text)\n";
    let tests = "from click_fmt.other import wrap_text\n\n\ndef test_wrap():\n    assert wrap_text(\"hi\") == \"hi\"\n";
    let mut owners = extract_owners(Path::new("click_fmt/textwrap.py"), textwrap);
    owners.extend(extract_owners(Path::new("click_fmt/other.py"), other));
    let parsed_tests = extract_tests(Path::new("tests/test_other.py"), tests);
    let owner = owners
        .iter()
        .find(|owner| {
            owner.file == Path::new("click_fmt/textwrap.py")
                && owner.qualified_name == "TextWrapper.indent_only"
        })
        .ok_or_else(|| "fixture must parse project `TextWrapper.indent_only`".to_string())?;
    let found = related_tests::helper_owner_call_candidates(owner, &owners, &parsed_tests);
    assert_eq!(
        found.len(),
        0,
        "stdlib import must not credit project owner"
    );
    Ok(())
}

#[test]
fn given_a_rebound_imported_class_name_then_no_edge_is_made() -> Result<(), String> {
    let source = format!(
        "{WRAP_TEXT_PY}\n\nTextWrapper = Other\n\nclass Other:\n    def indent_only(self, text):\n        return \"wrong\"\n"
    );
    assert_eq!(
        relations(&source, WRAP_TEXT_TEST_PY, "TextWrapper.indent_only")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn given_an_uncalled_helper_then_indent_only_stays_unrelated() -> Result<(), String> {
    let source = format!(
        "{WRAP_TEXT_PY}\n\ndef unused_helper(text):\n    wrapper = TextWrapper()\n    return wrapper.indent_only(text)\n"
    );
    let tests = "from src.formatting import wrap_text\n\n\ndef test_wrap():\n    assert wrap_text(\"hi\") == \"hi\"\n";
    assert_eq!(
        relations(&source, tests, "TextWrapper.indent_only")?,
        vec!["test_wrap via wrap_text as helper_owner_call".to_string()]
    );
    Ok(())
}

#[test]
fn given_a_direct_test_then_a_test_through_a_typed_receiver_changes_nothing() -> Result<(), String>
{
    // The reach-only relation is read only for an owner no test calls. A
    // method with a direct test keeps its verdict and its one related test
    // when another test also reaches it through `out.calc.months(...)`.
    let source = "class Calc:\n    def months(self, days):\n        return round(days / 30.5)\n\n\nclass Output:\n    def __init__(self):\n        self.calc = Calc()\n\n\ndef top(days, out: Output):\n    return out.calc.months(days)\n";
    let new_source = source.replacen("30.5", "30.4", 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let direct = "from src.lib import Calc\n\n\ndef test_months():\n    assert Calc().months(31) == 1\n    assert Calc().months(61) == 2\n";
    let classify = |tests: &[PythonTest]| {
        classify_change_with_source(
            Path::new("src/lib.py"),
            3,
            "        return round(days / 30.4)",
            Some("        return round(days / 30.5)"),
            &owners,
            tests,
            Some(&new_source),
        )
        .ok_or_else(|| "a literal change should classify".to_string())
    };
    let mut tests = extract_tests(Path::new("tests/test_lib.py"), direct);
    let alone = classify(&tests)?;
    tests.extend(extract_tests(
        Path::new("tests/test_top.py"),
        "from src.lib import Output, top\n\n\ndef test_top():\n    assert top(137, Output()) == 5\n",
    ));
    let with_far_test = classify(&tests)?;
    assert_eq!(alone.class, with_far_test.class);
    assert_eq!(alone.related_tests, with_far_test.related_tests);
    assert_eq!(alone.missing, with_far_test.missing);

    // With the far test alone the method is reached, and only weakly.
    let far_only = classify(&tests[1..])?;
    assert_eq!(far_only.class, ExposureClass::StaticUnknown, "{far_only:?}");
    assert_eq!(far_only.related_tests.len(), 1);
    Ok(())
}

/// #21667: the object is built where the method is called.
const PARSE_PY: &str = "class Parser:\n    def run(self, text):\n        return len(text)\n\n    def other(self, text):\n        return text\n\n\ndef parse(text):\n    return Parser().run(text)\n";
const PARSE_TEST_PY: &str =
    "from src.parser import parse\n\n\ndef test_parse():\n    assert parse(\"ab\") == 2\n";

#[test]
fn given_an_object_built_where_its_method_is_called_then_the_edge_is_made() -> Result<(), String> {
    for source in [
        PARSE_PY.to_string(),
        PARSE_PY.replace("Parser().run(text)", "Parser(1, strict=True).run(text)"),
        PARSE_PY.replace("return Parser()", "return 1 + Parser()"),
    ] {
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "Parser.run")?,
            vec!["test_parse via parse as helper_owner_call".to_string()],
            "{source}"
        );
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "Parser.other")?,
            Vec::<String>::new()
        );
    }
    Ok(())
}

#[test]
fn given_an_in_place_object_of_an_undetermined_class_then_no_edge_is_made() -> Result<(), String> {
    for (written, replacement) in [
        // The class name is a parameter, or a local, of the function.
        ("def parse(text):\n", "def parse(text, Parser):\n"),
        (
            "    return Parser()",
            "    Parser = make()\n    return Parser()",
        ),
        // A comprehension binds the class name.
        (
            "    return Parser().run(text)",
            "    return [Parser().run(text) for Parser in kinds][0]",
        ),
        // The object is not a direct construction of the class.
        ("return Parser()", "return make(Parser)"),
        ("return Parser()", "return Parser.build()"),
        // The method is replaced, decorated, or the class has a base.
        (
            "def parse(text):\n",
            "Parser.run = len\n\n\ndef parse(text):\n",
        ),
        ("    def run(", "    @cached\n    def run("),
        ("class Parser:", "class Parser(Base):"),
        // The call runs only if something calls the lambda.
        (
            "return Parser().run(text)",
            "return lambda: Parser().run(text)",
        ),
    ] {
        let source = PARSE_PY.replacen(written, replacement, 1);
        assert_ne!(source, PARSE_PY, "the fixture edit must apply");
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "Parser.run")?,
            Vec::<String>::new(),
            "{source}"
        );
    }
    Ok(())
}

/// #21667: the object is bound once in the module's own body.
const MODULE_PARSER_PY: &str = "class Parser:\n    def run(self, text):\n        return len(text)\n\n    def other(self, text):\n        return text\n\n\nclass Rival:\n    def run(self, text):\n        return text\n\n\n_parser = Parser()\n\n\ndef parse(text):\n    return _parser.run(text)\n\n\ndef spare(text):\n    return text\n";

#[test]
fn given_an_object_the_module_binds_once_then_the_edge_is_made() -> Result<(), String> {
    for source in [
        MODULE_PARSER_PY.to_string(),
        MODULE_PARSER_PY.replace("_parser = Parser()", "_parser = Parser(1, strict=True)"),
        // Another function's own `_parser` is another name.
        format!("{MODULE_PARSER_PY}\n\ndef build():\n    _parser = Rival()\n    return _parser\n"),
    ] {
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "Parser.run")?,
            vec!["test_parse via parse as helper_owner_call".to_string()],
            "{source}"
        );
        for method in ["Parser.other", "Rival.run"] {
            assert_eq!(
                relations(&source, PARSE_TEST_PY, method)?,
                Vec::<String>::new(),
                "{method}"
            );
        }
    }
    let spare_test =
        "from src.parser import spare\n\n\ndef test_spare():\n    assert spare(\"ab\") == \"ab\"\n";
    assert_eq!(
        relations(MODULE_PARSER_PY, spare_test, "Parser.run")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn given_a_module_object_that_may_be_another_then_no_edge_is_made() -> Result<(), String> {
    for (written, replacement) in [
        // The module binds the name again, or may.
        (
            "_parser = Parser()\n",
            "_parser = Parser()\n_parser = Rival()\n",
        ),
        (
            "_parser = Parser()\n",
            "_parser = Parser()\nif FAST:\n    _parser = Rival()\n",
        ),
        (
            "_parser = Parser()\n",
            "_parser = Parser()\n\n\ndef swap():\n    global _parser\n    _parser = Rival()\n",
        ),
        // The statement is not a plain assignment of a construction.
        ("_parser = Parser()\n", "_parser = make(Parser)\n"),
        ("_parser = Parser()\n", "_parser = shared = Parser()\n"),
        ("_parser = Parser()\n", "if FAST:\n    _parser = Parser()\n"),
        // It is of the other class that has a `run`.
        ("_parser = Parser()\n", "_parser = Rival()\n"),
        // The function reads a name of its own.
        ("def parse(text):\n", "def parse(text, _parser=None):\n"),
        ("def parse(text):\n", "def parse(text, *_parser):\n"),
        (
            "    return _parser.run(text)",
            "    _parser = Rival()\n    return _parser.run(text)",
        ),
        (
            "    return _parser.run(text)",
            "    return [_parser.run(text) for _parser in kinds][0]",
        ),
        // The class has a base, is bound twice, or its method is replaced.
        ("class Parser:", "class Parser(Rival):"),
        ("class Rival:", "class Parser:"),
        (
            "def parse(text):\n",
            "_parser.run = len\n\n\ndef parse(text):\n",
        ),
        // The call runs only if something calls the lambda.
        (
            "return _parser.run(text)",
            "return lambda: _parser.run(text)",
        ),
    ] {
        let source = MODULE_PARSER_PY.replacen(written, replacement, 1);
        assert_ne!(source, MODULE_PARSER_PY, "the fixture edit must apply");
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "Parser.run")?,
            Vec::<String>::new(),
            "{source}"
        );
    }
    Ok(())
}

/// #21667: the changed function is called by a method that `parse` runs on an
/// object it builds.
const CONVERT_PY: &str = "def convert(text):\n    return len(text) > 0\n\n\nclass Parser:\n    def run(self, text):\n        return convert(text)\n\n    def other(self, text):\n        return text\n\n\nclass Rival:\n    def run(self, text):\n        return text\n\n\ndef parse(text):\n    return Parser().run(text)\n\n\ndef spare(text):\n    return text\n";

#[test]
fn given_a_function_called_by_a_method_run_on_a_built_object_then_the_edge_is_made()
-> Result<(), String> {
    for source in [
        CONVERT_PY.to_string(),
        CONVERT_PY.replace(
            "    return Parser().run(text)",
            "    p = Parser()\n    return p.run(text)",
        ),
        CONVERT_PY.replace(
            "def parse(text):\n    return Parser().run(text)",
            "_parser = Parser()\n\n\ndef parse(text):\n    return _parser.run(text)",
        ),
    ] {
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "convert")?,
            vec!["test_parse via parse as helper_owner_call".to_string()],
            "{source}"
        );
        let owners = extract_owners(Path::new("src/parser.py"), &source);
        let tests = extract_tests(Path::new("tests/test_parser.py"), PARSE_TEST_PY);
        let found = classify_change(
            Path::new("src/parser.py"),
            2,
            "    return len(text) > 0",
            &owners,
            &tests,
        )
        .ok_or_else(|| "expected a finding for the changed function line".to_string())?;
        // Reach only: the exact assertion on `parse` is never graded.
        assert_ne!(found.class, ExposureClass::Exposed, "{found:?}");
        assert_eq!(found.related_tests.len(), 1);
        assert_eq!(
            found.related_tests[0].oracle_strength,
            OracleStrength::Unknown
        );
        let expected = "helper_owner_call: parse calls convert through Parser.run (test_parse)";
        assert!(
            found.evidence.iter().any(|line| line == expected),
            "{:?}",
            found.evidence
        );
    }
    Ok(())
}

#[test]
fn given_a_method_that_does_not_run_the_function_then_no_edge_is_made() -> Result<(), String> {
    for (written, replacement) in [
        // Another class of the same method name, or another method.
        ("return Parser().run(text)", "return Rival().run(text)"),
        ("return Parser().run(text)", "return Parser().other(text)"),
        // The class is not known.
        ("def parse(text):\n", "def parse(text, Parser):\n"),
        ("class Parser:", "class Parser(Base):"),
        // The method calls something else that spells the same, or only
        // defines a function that would make the call.
        (
            "def run(self, text):\n        return convert(text)",
            "def run(self, text, convert=len):\n        return convert(text)",
        ),
        (
            "        return convert(text)",
            "        convert = len\n        return convert(text)",
        ),
        ("return convert(text)", "return self.convert(text)"),
        (
            "        return convert(text)",
            "        def later():\n            return convert(text)\n        return text",
        ),
        // The function's name is bound again.
        ("\n\nclass Parser:", "\n\nconvert = len\n\n\nclass Parser:"),
    ] {
        let source = CONVERT_PY.replacen(written, replacement, 1);
        assert_ne!(source, CONVERT_PY, "the fixture edit must apply");
        assert_eq!(
            relations(&source, PARSE_TEST_PY, "convert")?,
            Vec::<String>::new(),
            "{source}"
        );
    }
    let spare_test =
        "from src.parser import spare\n\n\ndef test_spare():\n    assert spare(\"ab\") == \"ab\"\n";
    assert_eq!(
        relations(CONVERT_PY, spare_test, "convert")?,
        Vec::<String>::new()
    );
    Ok(())
}
