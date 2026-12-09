#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;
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
