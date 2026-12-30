#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::module_value::ForeignIndex;
use crate::analysis::language::python::owners_tests::extract_owners;
use crate::analysis::language::python::source_facts::parse_module_result;
use std::path::Path;

type Check = Result<(), String>;

fn names(source: &str) -> Result<Vec<String>, String> {
    let module = match parse_module_result(Path::new("m.py"), source)? {
        ast::Mod::Module(module) => module,
        _ => return Err("expected a module".to_string()),
    };
    Ok(live_conditional_functions(source, &module.body)
        .into_iter()
        .filter_map(|stmt| match stmt {
            Stmt::FunctionDef(function) => Some(function.name.to_string()),
            _ => None,
        })
        .collect())
}

#[test]
fn decided_version_conditions_name_the_live_definition() -> Check {
    let live = "import sys\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\nelse:\n    def f():\n        return 2\n";
    assert_eq!(names(live)?, ["f"]);
    let dead_first = "import sys\n\nif sys.version_info < (3,):\n    def f():\n        return 2\nelse:\n    def f():\n        return 1\n";
    assert_eq!(names(dead_first)?, ["f"]);
    let python_two =
        "import sys\n\nif sys.version_info > (2, 7):\n    def f():\n        return 1\n";
    assert_eq!(names(python_two)?, ["f"]);
    Ok(())
}

#[test]
fn undecided_or_shadowed_conditions_name_nothing() -> Check {
    for source in [
        // The answer depends on the minor version.
        "import sys\n\nif sys.version_info >= (3, 8):\n    def f():\n        return 1\n",
        // Not a version comparison.
        "import sys\n\nif sys.platform == 'linux':\n    def f():\n        return 1\n",
        // `sys` is not the plain import.
        "import sys as s\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n",
        "def sys():\n    pass\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n",
        // A second live binding of the name.
        "import sys\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n\nf = wrap(f)\n",
        "import sys\n\ndef f():\n    return 0\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n",
        // A dynamic writer can rebind the name.
        "import sys\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n\nglobals()['f'] = g\n",
        // A star import can bind `sys` or the name.
        "from os import *\nimport sys\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\n",
    ] {
        assert!(names(source)?.is_empty(), "{source}");
    }
    Ok(())
}

#[test]
fn the_dead_arm_is_never_named() -> Check {
    let source = "import sys\n\nif sys.version_info >= (3, 0):\n    def f():\n        return 1\nelse:\n    def g():\n        return 2\n";
    assert_eq!(names(source)?, ["f"]);
    Ok(())
}

/// Each collected definition and how #20409 binds it.
fn bindings(source: &str) -> Result<Vec<(String, &'static str)>, String> {
    let module = match parse_module_result(Path::new("m.py"), source)? {
        ast::Mod::Module(module) => module,
        _ => return Err("expected a module".to_string()),
    };
    Ok(conditional_definitions(source, &module.body)
        .into_iter()
        .filter_map(|(stmt, binding)| {
            let kind = match binding {
                ConditionalDefinition::Unconditional => "unconditional",
                ConditionalDefinition::Sole => "sole",
                ConditionalDefinition::Decided => "decided",
                ConditionalDefinition::Unestablished { .. } => "unestablished",
                ConditionalDefinition::MayBeMissing { .. } => "may be missing",
            };
            Some((definition_name(stmt)?.to_string(), kind))
        })
        .collect())
}

fn kinds(source: &str) -> Result<Vec<&'static str>, String> {
    Ok(bindings(source)?
        .into_iter()
        .map(|(_, kind)| kind)
        .collect())
}

#[test]
fn a_single_binding_under_if_or_try_is_its_own_definition() -> Check {
    for source in [
        "import sys\n\nif sys.platform == 'linux':\n    class C():\n        pass\n",
        "import sys\n\nif sys.version_info >= (3, 11):\n    def f():\n        pass\n",
        "try:\n    class C():\n        pass\nexcept ImportError:\n    raise\n",
        "import os\n\nif os.name:\n    pass\nelif os.sep:\n    def f():\n        pass\n",
    ] {
        assert_eq!(kinds(source)?, ["sole"], "{source}");
    }
    // A block that always runs binds its name wherever the module does.
    for source in [
        "try:\n    pass\nfinally:\n    def f():\n        pass\n",
        "if 1:\n    def f():\n        pass\n",
    ] {
        assert_eq!(kinds(source)?, ["decided"], "{source}");
    }
    Ok(())
}

#[test]
fn another_binding_or_a_rebind_leaves_the_definition_unestablished() -> Check {
    let conditional = "if (x):\n    def f():\n        pass\n";
    for rebind in [
        "f = g\n",
        "f += 1\n",
        "f: object = g\n",
        "del f\n",
        "def f():\n    pass\n",
        "class f():\n    pass\n",
        "import f\n",
        "from m import f\n",
        "for f in items:\n    pass\n",
        "with (ctx() as f):\n    pass\n",
        "try:\n    pass\nexcept ValueError as f :\n    pass\n",
        "from m import *\n",
        "(f := g)\n",
        "def w():\n    global f\n    f = 1\n",
        "globals()['f'] = g\n",
        "other.f = g\n",
        "def __getattr__(name):\n    return None\n",
    ] {
        let source = format!("{conditional}{rebind}");
        let found = bindings(&source)?;
        assert!(
            !found.is_empty() && found.iter().all(|(_, kind)| *kind == "unestablished"),
            "{source}: {found:?}"
        );
    }
    // A method of a conditional class replaced by attribute.
    assert_eq!(
        kinds("if (x):\n    class C():\n        def m(self):\n            pass\nC.m = g\n")?,
        ["unestablished"]
    );
    // Both arms of an undecided test, and a `try` fallback.
    for source in [
        "import sys\n\nif sys.version_info >= (3, 11):\n    class C():\n        pass\nelse:\n    class C():\n        pass\n",
        "try:\n    class C():\n        pass\nexcept ImportError:\n    class C():\n        pass\n",
    ] {
        assert_eq!(
            kinds(source)?,
            ["unestablished", "unestablished"],
            "{source}"
        );
    }
    // A guard that runs only when the file is the script.
    assert_eq!(
        kinds("if __name__ == '__main__':\n    def f():\n        pass\n")?,
        ["unestablished"]
    );
    Ok(())
}

#[test]
fn a_type_checking_flag_decides_only_when_it_is_typings() -> Check {
    let arms = "if TYPE_CHECKING:\n    def f():\n        pass\nelse:\n    def f():\n        pass\n";
    let typed = format!("from typing import TYPE_CHECKING\n\n{arms}");
    assert_eq!(kinds(&typed)?, ["decided"]);
    let negated = "import typing\n\nif not typing.TYPE_CHECKING:\n    def f():\n        pass\n";
    assert_eq!(kinds(negated)?, ["decided"]);
    for source in [
        format!("TYPE_CHECKING = True\n\n{arms}"),
        format!("from settings import TYPE_CHECKING\n\n{arms}"),
        format!("from typing import TYPE_CHECKING\nTYPE_CHECKING = True\n\n{arms}"),
    ] {
        assert_eq!(
            kinds(&source)?,
            ["unestablished", "unestablished"],
            "{source}"
        );
    }
    assert!(
        kinds("if False:\n    def f():\n        pass\nif 0:\n    def g():\n        pass\n")?
            .is_empty()
    );
    Ok(())
}

#[test]
fn a_later_block_that_may_replace_a_top_level_definition_marks_it() -> Check {
    let top = "def f():\n    pass\n";
    let block = "if (x):\n    def f():\n        pass\n";
    assert_eq!(
        kinds(&format!("{top}{block}"))?,
        ["unestablished", "unestablished"]
    );
    // The later top-level definition always wins.
    assert_eq!(kinds(&format!("{block}{top}"))?, ["unestablished"]);
    // A block that never runs replaces nothing.
    assert_eq!(
        kinds(&format!("{top}if False:\n    def f():\n        pass\n"))?,
        Vec::<&str>::new()
    );
    Ok(())
}

#[test]
fn loops_with_blocks_and_nested_scopes_are_left_alone() -> Check {
    for source in [
        "for x in (y):\n    def f():\n        pass\n",
        "while (x):\n    def f():\n        pass\n",
        "with (x):\n    def f():\n        pass\n",
        "def g():\n    if (x):\n        def f():\n            pass\n",
        "class C():\n    if (x):\n        def f(self):\n            pass\n",
    ] {
        assert!(bindings(source)?.is_empty(), "{source}");
    }
    Ok(())
}

#[test]
fn conditional_members_are_owners_and_unestablished_ones_call_nothing() -> Check {
    let file = Path::new("app.py");
    let source = "def helper():\n    return 1\n\n\nif (x):\n    class C():\n        def m(self):\n            return helper()\n\n        def n(self):\n            return self.m()\n\nif (y):\n    def g():\n        return helper()\nelse:\n    def g():\n        return 2\n";
    let owners = extract_owners(file, source);
    let method = owners
        .iter()
        .find(|owner| owner.qualified_name == "C.m")
        .ok_or("no method owner")?;
    assert_eq!(method.conditional, ConditionalDefinition::Sole);
    // A test that allows for a missing `C` never runs `helper`.
    assert!(method.module_callees.is_empty());
    let sibling = owners
        .iter()
        .find(|owner| owner.qualified_name == "C.n")
        .ok_or("no sibling owner")?;
    assert_eq!(sibling.same_class_callees, ["m"]);
    for owner in owners.iter().filter(|owner| owner.name == "g") {
        assert!(matches!(
            owner.conditional,
            ConditionalDefinition::Unestablished { .. }
        ));
        assert!(owner.module_callees.is_empty());
    }
    assert_eq!(owners.iter().filter(|owner| owner.name == "g").count(), 2);
    Ok(())
}

#[test]
fn a_top_level_definition_a_block_may_replace_keeps_its_calls() -> Check {
    let file = Path::new("app.py");
    let source = "import os\n\n\ndef helper(a):\n    return a + 1\n\n\ndef f(a):\n    return helper(a)\n\n\nclass C():\n    def m(self, a):\n        return helper(a)\n\n\nif os.name == 'nt':\n    def f(a):\n        return helper(a) + 1\n\n    class C():\n        def m(self, a):\n            return helper(a) + 1\n";
    let owners = extract_owners(file, source);
    // The later copy may not run at all, so it still relates nothing.
    for (name, callees) in [
        ("f", [vec!["helper".to_string()], Vec::new()]),
        ("C.m", [vec!["helper".to_string()], Vec::new()]),
    ] {
        let mut found: Vec<_> = owners
            .iter()
            .filter(|owner| owner.qualified_name == name)
            .collect();
        found.sort_by_key(|owner| owner.start_line);
        assert_eq!(
            found
                .iter()
                .map(|owner| owner.module_callees.clone())
                .collect::<Vec<_>>(),
            callees,
            "{name}"
        );
        assert!(
            found.iter().all(|owner| matches!(
                owner.conditional,
                ConditionalDefinition::Unestablished { .. }
            )),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn another_file_or_a_shadowed_typing_withdraws_a_conditional_definition() -> Check {
    let file = Path::new("app.py");
    let source = "from typing import TYPE_CHECKING\n\nif (x):\n    class C():\n        def m(self):\n            return 1\n\nif not TYPE_CHECKING:\n    def f():\n        return 2\n";
    let binding = |foreign_source: &str, typing_shadowed: bool| {
        let mut owners = extract_owners(file, source);
        let foreign = ForeignIndex::build_with_prior(
            [(file, source), (Path::new("conftest.py"), foreign_source)].into_iter(),
            false,
            &Default::default(),
        )
        .excluding(file);
        retain_workspace_certain(&mut owners, file, &foreign);
        if typing_shadowed {
            withdraw_decided_by_a_shadowed_typing(&mut owners, file);
        }
        ["C.m", "f"].map(|name| {
            owners
                .iter()
                .find(|owner| owner.qualified_name == name)
                .map(|owner| {
                    matches!(
                        owner.conditional,
                        ConditionalDefinition::Unestablished { .. }
                    )
                })
        })
    };
    assert_eq!(binding("", false), [Some(false), Some(false)]);
    assert_eq!(
        binding("import app\napp.C = object\n", false),
        [Some(true), Some(false)]
    );
    assert_eq!(
        binding("import typing\ntyping.TYPE_CHECKING = True\n", false),
        [Some(false), Some(true)]
    );
    assert_eq!(binding("", true), [Some(false), Some(true)]);
    assert_eq!(
        binding("import sys\nsys.version_info = (2, 7)\n", false),
        [Some(false), Some(true)]
    );
    Ok(())
}
