#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::classify::classify_change_with_old;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::domain::ExposureClass;
use rustpython_parser::ast::Mod;
use std::path::Path;

type Check = Result<(), String>;

/// Each nested method's name and whether another branch may replace it.
fn nested(source: &str) -> Result<Vec<(String, bool)>, String> {
    let Mod::Module(module) = parse_module_result(Path::new("m.py"), source)? else {
        return Err("expected a module".to_string());
    };
    let Some(Stmt::ClassDef(class)) = module.body.last() else {
        return Err("expected a class".to_string());
    };
    let found = conditional_methods(&class.body, source);
    found
        .nested
        .iter()
        .map(|stmt| match stmt {
            Stmt::FunctionDef(function) => {
                Ok((function.name.to_string(), found.may_be_replaced(stmt)))
            }
            Stmt::AsyncFunctionDef(function) => {
                Ok((function.name.to_string(), found.may_be_replaced(stmt)))
            }
            _ => Err("expected a def".to_string()),
        })
        .collect()
}

fn method(name: &str, replaceable: bool) -> (String, bool) {
    (name.to_string(), replaceable)
}

#[test]
fn a_method_under_one_branch_is_named_and_certain() -> Check {
    let source = "class Box:\n    if ready:\n        def dump(self):\n            return 1\n    else:\n        dump = None\n";
    assert_eq!(nested(source)?, [method("dump", false)]);
    Ok(())
}

#[test]
fn two_versions_that_both_work_may_replace_each_other() -> Check {
    let source = "class Box:\n    if ready:\n        def dump(self):\n            return 1\n    elif other:\n        async def dump(self):\n            return 2\n";
    assert_eq!(
        nested(source)?,
        [method("dump", true), method("dump", true)]
    );
    let attempt = "class Box:\n    try:\n        def dump(self):\n            return 1\n    except ImportError:\n        dump = fallback\n";
    assert_eq!(nested(attempt)?, [method("dump", true)]);
    Ok(())
}

#[test]
fn a_version_that_only_raises_does_not_hide_the_one_that_works() -> Check {
    let source = "class Box:\n    if ready:\n        def dump(self):\n            return 1\n    else:\n        def dump(self):\n            'Not installed.'\n            raise ValueError('no writer')\n";
    assert_eq!(
        nested(source)?,
        [method("dump", false), method("dump", true)]
    );
    Ok(())
}

#[test]
fn a_property_pair_and_a_typing_only_block_are_one_version() -> Check {
    let pair = "class Box:\n    @property\n    def size(self):\n        return 1\n\n    if ready:\n        @size.setter\n        def size(self, value):\n            self.value = value\n";
    assert_eq!(nested(pair)?, [method("size", false)]);
    let typing = "class Box:\n    if TYPE_CHECKING:\n        def dump(self): ...\n    else:\n        def dump(self):\n            return 1\n";
    assert_eq!(nested(typing)?, [method("dump", false)]);
    Ok(())
}

#[test]
fn a_direct_method_that_a_later_block_defines_again_may_be_replaced() -> Check {
    let source = "class Box:\n    def dump(self):\n        return 1\n\n    if ready:\n        def dump(self):\n            return 2\n";
    let Mod::Module(module) = parse_module_result(Path::new("m.py"), source)? else {
        return Err("expected a module".to_string());
    };
    let Some(Stmt::ClassDef(class)) = module.body.last() else {
        return Err("expected a class".to_string());
    };
    let direct = class.body.first().ok_or("expected a method")?;
    assert!(conditional_methods(&class.body, source).may_be_replaced(direct));
    Ok(())
}

/// How the `def dump` whose body returns `edited` reads.
#[derive(Debug, PartialEq)]
enum Reading {
    Runs,
    MayBeReplaced,
    Replaced,
    ClassOwned,
}

fn edited(body: &str) -> Result<Reading, String> {
    let source = format!("class Box:\n{body}");
    let marker = source.find("edited").ok_or("expected a marker")?;
    let Mod::Module(module) = parse_module_result(Path::new("m.py"), &source)? else {
        return Err("expected a module".to_string());
    };
    let Some(Stmt::ClassDef(class)) = module.body.last() else {
        return Err("expected a class".to_string());
    };
    let found = conditional_methods(&class.body, &source);
    Ok(class
        .body
        .iter()
        .chain(found.nested.iter().copied())
        .filter(|stmt| matches!(stmt, Stmt::FunctionDef(_)))
        .find(|stmt| (usize::from(stmt.start())..usize::from(stmt.end())).contains(&marker))
        .map_or(Reading::ClassOwned, |stmt| {
            if found.is_replaced(stmt) {
                Reading::Replaced
            } else if found.may_be_replaced(stmt) {
                Reading::MayBeReplaced
            } else {
                Reading::Runs
            }
        }))
}

const DEF: &str = "    def dump(self):\n        return edited\n";
const DEF_IN_IF: &str = "    if on:\n        def dump(self):\n            return edited\n";

fn each(expected: Reading, bodies: &[String]) -> Check {
    for body in bodies {
        assert_eq!(edited(body)?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn a_later_binding_in_the_class_body_replaces_the_method() -> Check {
    each(
        Reading::Replaced,
        &[
            format!("{DEF}    dump = alt\n"),
            format!("{DEF}    dump: object = alt\n"),
            format!("{DEF}    dump, load = alt, alt\n"),
            format!("{DEF}    [load, *dump] = alts\n"),
            format!("{DEF}    from m import dump\n"),
            format!("{DEF}    class dump: pass\n"),
            format!("{DEF}    for dump in alts: pass\n"),
            format!("{DEF}    del dump\n"),
            format!("{DEF}    load = dump\n    dump = alt\n"),
            format!("{DEF}    dump = alt if on else dump\n"),
            format!("{DEF}    def dump(self): return 2\n"),
            format!("{DEF}    with cm():\n        def dump(self): return 2\n"),
            format!("{DEF_IN_IF}    dump = alt\n"),
        ],
    )
}

#[test]
fn a_binding_in_another_branch_may_replace_the_method() -> Check {
    each(
        Reading::MayBeReplaced,
        &[
            format!("{DEF}    if on:\n        dump: object = alt\n"),
            format!("{DEF_IN_IF}    else:\n        dump, load = alt, alt\n"),
            format!("{DEF}    for i in rows:\n        def dump(self): return 2\n"),
            format!("{DEF}    match on:\n        case 1:\n            dump = alt\n"),
            "    if not TYPE_CHECKING:\n        def dump(self): return 1\n    else:\n        def dump(self): return edited\n".to_string(),
            "    TYPE_CHECKING = True\n    if TYPE_CHECKING:\n        def dump(self): return 1\n    else:\n        def dump(self): return edited\n".to_string(),
        ],
    )
}

#[test]
fn a_wrapper_an_absence_or_an_earlier_binding_is_no_second_version() -> Check {
    each(
        Reading::Runs,
        &[
            format!("{DEF}    dump = decorator(dump)\n"),
            format!("{DEF}    if on:\n        dump = staticmethod(dump)\n"),
            format!("{DEF}    _dump = dump\n    dump = decorator(_dump)\n"),
            format!("{DEF}    dump, load = keep(dump), alt\n"),
            format!("{DEF}    dump: object\n"),
            format!("{DEF}    if on:\n        del dump\n"),
            format!("{DEF}    load = dump\n"),
            format!("    dump = alt\n{DEF}"),
            format!("    if on:\n        dump = alt\n{DEF}"),
            format!("    def dump(self): return 2\n{DEF}"),
            format!("    @overload\n{DEF}    def dump(self): return 2\n"),
            format!("{DEF_IN_IF}    else:\n        def dump(self):\n            msg = 'no'\n            raise NotImplementedError(msg)\n"),
            "    if not TYPE_CHECKING:\n        def dump(self): return edited\n    else:\n        def dump(self): return 2\n".to_string(),
        ],
    )
}

#[test]
fn a_def_in_a_block_is_its_own_method_unless_a_loop_reads_the_function() -> Check {
    each(
        Reading::Runs,
        &[
            "    with cm():\n        def dump(self): return edited\n".to_string(),
            "    for i in rows:\n        def dump(self): return edited\n".to_string(),
            "    while on:\n        def dump(self): return edited\n".to_string(),
            "    match on:\n        case 1:\n            def dump(self): return edited\n"
                .to_string(),
        ],
    )?;
    each(
        Reading::ClassOwned,
        &["    for key in rows:\n        def make(self): return edited\n        vars()[key] = make\n".to_string()],
    )
}

#[test]
fn a_stand_in_that_can_return_is_a_second_version() -> Check {
    for body in [
        "if x: return 1\n            raise E",
        "msg = yield\n            raise E(msg)",
        "pass",
    ] {
        let source = format!("{DEF_IN_IF}    else:\n        def dump(self):\n            {body}\n");
        assert_eq!(edited(&source)?, Reading::MayBeReplaced, "{body}");
    }
    Ok(())
}

#[test]
fn setters_in_two_branches_may_replace_each_other() -> Check {
    let setter = |value: &str| {
        format!("        @size.setter\n        def size(self, v): self.v = {value}\n")
    };
    let body = format!(
        "    @property\n    def size(self): return 1\n    if on:\n{}    else:\n{}",
        setter("edited"),
        setter("v")
    );
    assert_eq!(edited(&body)?, Reading::MayBeReplaced);
    Ok(())
}

/// The class of an edit of `return "a" * x` in `Box.dump`.
fn verdict(body: &str, test: &str) -> Result<ExposureClass, String> {
    verdict_in(&format!("class Box:\n{body}"), test)
}

fn verdict_in(source: &str, test: &str) -> Result<ExposureClass, String> {
    let new = "return \"c\" * x";
    let index = source
        .lines()
        .position(|line| line.trim() == new)
        .ok_or("expected the edited line")?;
    let line = source.lines().nth(index).unwrap_or_default();
    let old = line.replace("\"c\"", "\"a\"");
    let owners = extract_owners(Path::new("lib.py"), source);
    let tests = extract_tests(
        Path::new("test_lib.py"),
        &format!("from lib import Box\n\n\n{test}"),
    );
    classify_change_with_old(
        Path::new("lib.py"),
        index + 1,
        line,
        Some(&old),
        &owners,
        &tests,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding".to_string())
}

const PLAIN_TEST: &str = "def test_dump():\n    assert Box().dump(2) == \"aa\"\n";
const EDIT: &str = "    def dump(self, x):\n        return \"c\" * x\n";
const EDIT_IN_IF: &str = "    if on:\n        def dump(self, x):\n            return \"c\" * x\n    else:\n        def dump(self, x):\n            raise ValueError(\"no\")\n";

#[test]
fn a_replaced_method_is_not_credited_and_a_wrapped_one_is() -> Check {
    for (rest, expected) in [
        ("", ExposureClass::Exposed),
        ("    dump = keep(dump)\n", ExposureClass::Exposed),
        ("    dump = alt\n", ExposureClass::StaticUnknown),
        ("    dump: object = alt\n", ExposureClass::StaticUnknown),
        ("    dump, load = alt, alt\n", ExposureClass::StaticUnknown),
    ] {
        assert_eq!(
            verdict(&format!("{EDIT}{rest}"), PLAIN_TEST)?,
            expected,
            "{rest}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_absorbs_a_failed_call_does_not_credit_a_skippable_method() -> Check {
    assert_eq!(verdict(EDIT_IN_IF, PLAIN_TEST)?, ExposureClass::Exposed);
    let raises_after =
        format!("{PLAIN_TEST}    with pytest.raises(TypeError):\n        Box().dump(2, 3)\n");
    assert_eq!(verdict(EDIT_IN_IF, &raises_after)?, ExposureClass::Exposed);
    for test in [
        "def test_dump():\n    try:\n        assert Box().dump(2) == \"aa\"\n    except ValueError:\n        pass\n",
        "def test_dump():\n    if hasattr(Box, \"dump\"):\n        assert Box().dump(2) == \"aa\"\n",
    ] {
        assert_ne!(verdict(EDIT_IN_IF, test)?, ExposureClass::Exposed, "{test}");
        assert_eq!(verdict(EDIT, test)?, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}

#[test]
fn a_type_checking_name_the_file_binds_itself_is_an_ordinary_condition() -> Check {
    let class = "class Box:\n    if TYPE_CHECKING:\n        def dump(self): return 1\n    else:\n        def dump(self): return 2\n";
    for (head, replaceable) in [
        ("from typing import TYPE_CHECKING\n", false),
        ("TYPE_CHECKING = False\n", false),
        ("TYPE_CHECKING = True\n", true),
        ("TYPE_CHECKING: bool = True\n", true),
        ("from flags import DEBUG as TYPE_CHECKING\n", true),
    ] {
        let found = nested(&format!("{head}{class}"))?;
        assert_eq!(found.last(), Some(&method("dump", replaceable)), "{head}");
    }
    Ok(())
}

#[test]
fn a_skipped_method_that_something_else_may_supply_is_not_credited() -> Check {
    let head = "class Box:\n";
    let method = "    if on:\n        def dump(self, x):\n            return \"c\" * x\n";
    let other = "    def dump(self, x):\n        return \"a\" * x\n";
    for (before, class, after, credited) in [
        ("", head, String::new(), true),
        ("", "class Box(dict):\n", String::new(), true),
        (
            "class Base:\n    kind = 1\n",
            "class Box(Base):\n",
            String::new(),
            true,
        ),
        (
            "import dataclasses\n",
            "@dataclasses.dataclass\nclass Box:\n",
            String::new(),
            true,
        ),
        ("", "class Box(Base):\n", String::new(), false),
        (
            &format!("class Base:\n{other}"),
            "class Box(Base):\n",
            String::new(),
            false,
        ),
        (
            "",
            head,
            "    def __getattr__(self, name):\n        return alt\n".to_string(),
            false,
        ),
        ("", head, "Box.dump = alt\n".to_string(), false),
        ("", head, "setattr(Box, \"dump\", alt)\n".to_string(), false),
        ("", "@deco\nclass Box:\n", String::new(), false),
    ] {
        let source = format!("{before}{class}{method}{after}");
        let class = verdict_in(&source, PLAIN_TEST)?;
        assert_eq!(class == ExposureClass::Exposed, credited, "{source}");
    }
    let stand_in = "    else:\n        def dump(self, x):\n            raise ValueError(\"no\")\n";
    let named = format!("class Box(Base):\n{method}{stand_in}");
    assert_eq!(verdict_in(&named, PLAIN_TEST)?, ExposureClass::Exposed);
    let patched = format!("{named}Box.dump = alt\n");
    assert_ne!(verdict_in(&patched, PLAIN_TEST)?, ExposureClass::Exposed);
    let deleted =
        format!("class Base:\n{other}class Box(Base):\n{EDIT}    if on:\n        del dump\n");
    assert_ne!(verdict_in(&deleted, PLAIN_TEST)?, ExposureClass::Exposed);
    Ok(())
}
