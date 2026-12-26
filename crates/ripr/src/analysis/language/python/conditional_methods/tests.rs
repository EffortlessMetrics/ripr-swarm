#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::source_facts::parse_module_result;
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
    let found = conditional_methods(&class.body);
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
    assert!(conditional_methods(&class.body).may_be_replaced(direct));
    Ok(())
}
