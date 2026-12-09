#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

const LOGGED: &str = "import functools\n\nLOG = []\n\n\ndef logged(fn):\n    @functools.wraps(fn)\n    def inner(*args):\n        LOG.append(fn.__name__)\n        return fn(*args)\n\n    return inner\n";

fn owner() -> PythonOwner {
    super::super::static_limits::tests::owner_with(&["logged"], Vec::new())
}

fn forwarding(source: &str) -> bool {
    is_forwarding_decorator("logged", &owner(), source)
}

#[test]
fn logging_wrapper_that_returns_the_call_forwards() {
    assert!(forwarding(LOGGED));
}

#[test]
fn kwargs_forwarding_wrapper_forwards() {
    let source = LOGGED.replace("(*args)", "(*args, **kwargs)");
    assert!(forwarding(&source));
}

#[test]
fn wrapper_without_functools_wraps_forwards() {
    let source = LOGGED.replace("    @functools.wraps(fn)\n", "");
    assert!(forwarding(&source));
}

#[test]
fn transforming_wrapper_does_not_forward() {
    let source = LOGGED.replace("return fn(*args)", "return fn(*args) + 1");
    assert!(!forwarding(&source));
}

#[test]
fn argument_rewriting_wrapper_does_not_forward() {
    let source = LOGGED.replace("return fn(*args)", "return fn(*args[::-1])");
    assert!(!forwarding(&source));
}

#[test]
fn swallowing_wrapper_does_not_forward() {
    let source = "import functools\n\n\ndef logged(fn):\n    @functools.wraps(fn)\n    def inner(*args):\n        try:\n            return fn(*args)\n        except ValueError:\n            return None\n\n    return inner\n";
    assert!(!forwarding(source));
}

#[test]
fn side_effect_that_calls_the_function_does_not_forward() {
    let source = LOGGED.replace("LOG.append(fn.__name__)", "LOG.append(fn(0))");
    assert!(!forwarding(&source));
}

#[test]
fn side_effect_that_touches_the_arguments_does_not_forward() {
    let source = LOGGED.replace("LOG.append(fn.__name__)", "LOG.append(args)");
    assert!(!forwarding(&source));
}

#[test]
fn extra_decorator_on_the_wrapper_does_not_forward() {
    let source = LOGGED.replace("    @functools.wraps(fn)\n", "    @other(fn)\n");
    assert!(!forwarding(&source));
}

#[test]
fn wrapper_returning_something_else_does_not_forward() {
    let source = LOGGED.replace("    return inner\n", "    return fn\n");
    assert!(!forwarding(&source));
}

#[test]
fn rebound_decorator_does_not_forward() {
    let source = format!("{LOGGED}\nlogged = other\n");
    assert!(!forwarding(&source));
}

#[test]
fn decorator_defined_elsewhere_does_not_forward() {
    let source = "from helpers import logged\n";
    assert!(!forwarding(source));
    assert!(!is_forwarding_decorator("logged", &owner(), ""));
}

#[test]
fn dotted_or_called_decorators_do_not_forward() {
    assert!(!is_forwarding_decorator("mod.logged", &owner(), LOGGED));
    assert!(!is_forwarding_decorator("logged(3)", &owner(), LOGGED));
}

#[test]
fn unparsable_source_does_not_forward() {
    assert!(!forwarding("def logged(fn:\n"));
}

#[test]
fn aliased_functools_wraps_does_not_forward() {
    let source = LOGGED.replace("import functools", "import functools as ft");
    assert!(!forwarding(&source));
}

#[test]
fn dunder_call_on_the_function_does_not_forward() {
    let source = LOGGED.replace("LOG.append(fn.__name__)", "LOG.append(fn.__call__(0))");
    assert!(!forwarding(&source));
    let source = LOGGED.replace("LOG.append(fn.__name__)", "LOG.append(fn.__name__.upper())");
    assert!(!forwarding(&source));
}

#[test]
fn yield_in_a_side_effect_does_not_forward() {
    let source = LOGGED.replace("LOG.append(fn.__name__)", "LOG.append((yield))");
    assert!(!forwarding(&source));
}

#[test]
fn called_decorator_spelling_does_not_forward() {
    let called = format!("{LOGGED}\n\n@logged(transform)\ndef double(x):\n    return x\n");
    assert!(!is_forwarding_decorator("logged", &owner(), &called));
    let bare = format!("{LOGGED}\n\n@logged\ndef double(x):\n    return x\n");
    assert!(is_forwarding_decorator("logged", &owner(), &bare));
}

#[test]
fn method_owner_does_not_forward() {
    let mut method = owner();
    method.class_path = "C".to_string();
    assert!(!is_forwarding_decorator("logged", &method, LOGGED));
}

#[test]
fn grouped_or_wrapped_decorator_calls_do_not_forward() {
    for spelling in [
        "@(logged)(1)",
        "@logged.attr",
        "@wrap(logged)",
        "@ logged (1)",
    ] {
        let source = format!("{LOGGED}\n\n{spelling}\ndef double(x):\n    return x\n");
        assert!(!forwarding(&source), "{spelling}");
    }
    let commented = format!("{LOGGED}\n\n@logged  # note\ndef double(x):\n    return x\n");
    assert!(forwarding(&commented));
}

#[test]
fn wrapper_shadowing_the_wrapped_function_does_not_forward() {
    let nested = "import functools\n\n\ndef logged(fn):\n    def fn(*args):\n        return fn(*args)\n\n    return fn\n";
    assert!(!forwarding(nested));
    let star = LOGGED
        .replace("inner(*args)", "inner(*fn)")
        .replace("fn(*args)", "fn(*fn)");
    assert!(!forwarding(&star));
    let double_star = LOGGED
        .replace("inner(*args)", "inner(*args, **fn)")
        .replace("fn(*args)", "fn(*args, **fn)");
    assert!(!forwarding(&double_star));
}
