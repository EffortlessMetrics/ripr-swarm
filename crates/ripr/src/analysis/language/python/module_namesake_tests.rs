#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for a module-level name a nested function only shares (#21882).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const SERVER: &str = "class Server:\n    def run(self, handler):\n        def app(environ):\n            environ['multi'] = True\n            return handler(environ)\n        return start(app)\n\n\ndef start(app):\n    return app\n\n\n";
const FACTORY: &str = "def make(handler):\n    def app(environ):\n        environ['multi'] = True\n        return handler(environ)\n    return app\n\n\n";
const PLAIN: &str = "def app():\n    return 'main'\n";

/// The class of `environ['multi']` once `False`, with `module` below the
/// nested function and `body` as the one test.
fn class_of(lib: &str, module: &str, body: &str) -> Result<ExposureClass, String> {
    let source = format!("{lib}{module}");
    let at = source
        .lines()
        .position(|text| text.trim() == "environ['multi'] = True")
        .ok_or("the source needs the changed line")?;
    let line = source.lines().nth(at).unwrap_or_default();
    let owners = extract_owners(Path::new("lib.py"), &source);
    let tests = extract_tests(
        Path::new("tests/test_lib.py"),
        &format!("import lib\nfrom lib import app\n\n\ndef test_it():\n    {body}\n"),
    );
    classify_change_with_source(
        Path::new("lib.py"),
        at + 1,
        line,
        Some(&line.replace("True", "False")),
        &owners,
        &tests,
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "the changed line should classify".to_string())
}

#[test]
fn a_test_of_the_modules_own_name_is_no_test_of_the_nested_function() -> Result<(), String> {
    for (module, body) in [
        (PLAIN, "assert lib.app() == 'main'"),
        (PLAIN, "assert app() == 'main'"),
        (
            "class Stack(list):\n    def __call__(self):\n        return self[-1]\n\n\napp = Stack([1])\n",
            "assert app() == 1",
        ),
        (
            "import os\n\n\ndef app():\n    return os.sep\n",
            "assert lib.app() == '/'",
        ),
    ] {
        for lib in [SERVER, FACTORY] {
            assert_eq!(
                class_of(lib, module, body)?,
                ExposureClass::NoStaticPath,
                "{lib}{module}{body}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_module_name_that_may_run_the_nested_function_keeps_the_credit() -> Result<(), String> {
    for module in [
        "app = make(str)\n",
        "def app(environ):\n    return make(str)(environ)\n",
        "inner = make(str)\n\n\ndef app(environ):\n    return inner(environ)\n",
        "app = Stack()\napp.append(make(str))\n",
        "app = Stack()\n\n\ndef fill():\n    app.append(make(str))\n\n\nfill()\n",
        "app = None\n\n\ndef fill():\n    global app\n    app = make(str)\n\n\nfill()\n",
        "from .other import build\n\napp = build()\n",
        "def app(environ):\n    return globals()['ma' + 'ke'](str)(environ)\n",
    ] {
        assert_eq!(
            class_of(FACTORY, module, "assert lib.app({}) == '{}'")?,
            ExposureClass::Exposed,
            "{module}"
        );
    }
    // The test also uses the factory, or a function that does.
    let builds = format!("{PLAIN}\n\ndef build(environ):\n    return make(str)(environ)\n");
    for body in [
        "assert lib.app() == 'main'\n    assert lib.build({}) == '{}'",
        "assert lib.app() == 'main'\n    assert lib.make(str)({}) == '{}'",
    ] {
        assert_ne!(
            class_of(FACTORY, &builds, body)?,
            ExposureClass::NoStaticPath,
            "{body}"
        );
    }
    Ok(())
}
