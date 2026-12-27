#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use rustpython_parser::ast::{Mod, Stmt};
use rustpython_parser::{Mode, parse};

/// The callees of the handler's own scope: `source` ends with the
/// handler's definition.
fn own_scope(source: &str) -> Vec<String> {
    own_scope_calls(source).callees
}

/// The calls of the handler's own scope that its scope awaits.
fn own_scope_calls(source: &str) -> OwnScopeCalls {
    let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<own-scope-test>") else {
        return OwnScopeCalls {
            callees: vec!["<did not parse>".to_owned()],
            awaited: Vec::new(),
        };
    };
    let body = match module.body.last() {
        Some(Stmt::FunctionDef(handler)) => &handler.body,
        Some(Stmt::AsyncFunctionDef(handler)) => &handler.body,
        _ => {
            return OwnScopeCalls {
                callees: vec!["<no handler>".to_owned()],
                awaited: Vec::new(),
            };
        }
    };
    own_scope_callees(source, body, &[])
}

#[test]
fn a_binding_inside_a_nested_scope_does_not_hide_the_handlers_own_call() {
    assert_eq!(
        own_scope(
            "def age():\n    def unused():\n        for is_adult in []:\n            pass\n        return is_adult\n    return is_adult(30)\n"
        ),
        ["is_adult"]
    );
}

#[test]
fn a_name_the_scope_binds_is_not_a_callee() {
    for (label, body) in [
        (
            "a nested def",
            "    def is_adult(value):\n        return True\n",
        ),
        (
            "a match capture",
            "    match {\"checker\": 1}:\n        case {\"checker\": is_adult}:\n            pass\n",
        ),
        ("an annotated assignment", "    is_adult: object = None\n"),
        ("a tuple target", "    (mode, is_adult) = (1, None)\n"),
        ("a chained assignment", "    checker = is_adult = None\n"),
        (
            "an except clause",
            "    try:\n        pass\n    except ValueError as is_adult:\n        pass\n",
        ),
        ("a walrus", "    if (is_adult := True):\n        pass\n"),
    ] {
        assert!(
            own_scope(&format!("def age():\n{body}    return is_adult(30)\n")).is_empty(),
            "{label}"
        );
    }
}

#[test]
fn a_nested_functions_header_is_read_and_its_block_is_not() {
    // The decorators, defaults and annotations of a nested definition
    // run while the handler runs; its block runs only when it is called.
    let inner = "    @adult(30)\n    def inner(check=is_ok(31), other: object = None) -> object:\n        return is_adult(32)\n";
    let first = format!("def age():\n{inner}    return True\n");
    let after_a_statement = format!("def age():\n    value = 1\n{inner}    return True\n");
    for (label, source) in [
        ("as the first statement", first),
        ("after a statement", after_a_statement),
    ] {
        assert_eq!(own_scope(&source), ["adult", "is_ok"], "{label}");
    }
}

#[test]
fn a_class_is_not_read_even_as_the_first_statement() {
    // A class's block runs at once, but in a namespace of its own.
    let source = "def age():\n    @adult(30)\n    class Inner:\n        other = is_ok(31)\n    return Inner\n";
    assert_eq!(own_scope(source), ["adult"]);
}

#[test]
fn a_lambda_is_read_only_in_its_parameters_defaults() {
    let source = "def age():\n    check = lambda value=is_ok(31): adult(value)\n    return check\n";
    assert_eq!(own_scope(source), ["is_ok"]);
}

#[test]
fn a_generator_expression_is_read_only_in_its_first_iterable() {
    // Python evaluates a generator expression's first iterable where the
    // expression is written; the rest runs when something iterates it.
    let source = "def age():\n    rows = (clean(row) for row in adult(30) if guard(31) for other in watch(32))\n    return rows\n";
    assert_eq!(own_scope(source), ["adult"]);
}

#[test]
fn a_comprehension_target_does_not_bind_the_scope() {
    // In every Python 3 comprehension the target belongs to the
    // comprehension's own scope, so the later call is the module's.
    let source =
        "def age():\n    checks = [is_adult for is_adult in [1]]\n    return is_adult(30)\n";
    assert_eq!(own_scope(source), ["is_adult"]);
}

#[test]
fn a_global_declaration_binds_nothing_and_a_nonlocal_name_is_not_read() {
    // `global is_adult` leaves the name the module's; `nonlocal` names a
    // binding of an enclosing function, which is not the module's.
    let declared = "def age():\n    global is_adult\n    return is_adult(30)\n";
    assert_eq!(own_scope(declared), ["is_adult"]);
    let enclosed = "def age():\n    nonlocal is_adult\n    return is_adult(30)\n";
    assert!(own_scope(enclosed).is_empty());
}

#[test]
fn a_nested_blocks_first_decorator_is_not_the_handlers_call() {
    // The inner definition's extent starts at `def`; its decorator runs
    // only when the block around it runs.
    let inner = "    def unused():\n        @is_adult(1)\n        def inner():\n            return 1\n    return {}\n";
    assert!(own_scope(&format!("def age():\n{inner}")).is_empty());
    let async_inner = "    async def unused():\n        @is_adult(1)\n        class Inner:\n            pass\n    return {}\n";
    assert!(own_scope(&format!("def age():\n{async_inner}")).is_empty());
    // Two levels down, and after a statement of its own.
    let deeper = "    def outer():\n        value = 1\n        def unused():\n            @is_adult(1)\n            def inner():\n                return 1\n    return {}\n";
    assert!(own_scope(&format!("def age():\n{deeper}")).is_empty());
    // The handler's own decorator on its own first statement is its call.
    let own = "def age():\n    @is_adult(1)\n    def inner():\n        return 1\n    return {}\n";
    assert_eq!(own_scope(own), ["is_adult"]);
}

#[test]
fn a_call_to_an_eager_comprehensions_target_is_not_the_helpers() {
    // A list, set or dict display runs at once, in a scope of its own:
    // its targets are locals there, in every generator.
    for (label, body) in [
        (
            "a list display",
            "    return [is_adult(x) for is_adult in rules]\n",
        ),
        (
            "a set display",
            "    return {is_adult(x) for is_adult in rules}\n",
        ),
        (
            "a dict key",
            "    return {is_adult(k): v for is_adult, v in rules}\n",
        ),
        (
            "a dict value",
            "    return {k: is_adult(v) for v, is_adult in rules}\n",
        ),
        (
            "a later iterable",
            "    return [y for x in xs for is_adult in [rules] for y in is_adult(x)]\n",
        ),
        (
            "a condition",
            "    return [x for x in xs for is_adult in [rules] if is_adult(x)]\n",
        ),
    ] {
        assert!(
            own_scope(&format!("def age():\n{body}")).is_empty(),
            "{label}"
        );
    }
    // Nested in a generator expression's first iterable, which is
    // evaluated where it is written; the display's own scope stands. The
    // handler's own call of `list` is read; the helper's is not.
    let nested = "def age():\n    return list(x for x in [is_adult(y) for is_adult in rules])\n";
    assert_eq!(own_scope(nested), ["list"]);
}

#[test]
fn an_eager_comprehensions_call_to_another_name_is_the_helpers() {
    // The display runs while the handler runs, and nothing local
    // shadows the helper there.
    for (label, body) in [
        (
            "a list display",
            "    return [is_adult(x) for x in rules]\n",
        ),
        (
            "a dict value",
            "    return {k: is_adult(v) for k, v in rules}\n",
        ),
        (
            "its first iterable",
            "    return [x for x in is_adult(rules)]\n",
        ),
        (
            "a later iterable",
            "    return [x for x in xs for y in is_adult(xs)]\n",
        ),
        ("a condition", "    return [x for x in xs if is_adult(x)]\n"),
        (
            "a target named otherwise",
            "    return [checker(x) for checker in rules]\n    return is_adult(30)\n",
        ),
    ] {
        assert_eq!(
            own_scope(&format!("def age():\n{body}")),
            ["is_adult"],
            "{label}"
        );
    }
}

#[test]
fn a_call_is_awaited_only_where_the_parse_shows_an_await() {
    // The body of a coroutine function runs only through an awaited call.
    let awaited = own_scope_calls("def age():\n    return await is_adult(30)\n");
    assert_eq!(awaited.callees, ["is_adult"]);
    assert_eq!(awaited.awaited, ["is_adult"]);

    // Parentheses and whitespace between the keyword and the name.
    for (label, body) in [
        ("parentheses", "    return await (is_adult(30))\n"),
        (
            "nested parentheses",
            "    return await (( is_adult(30) ))\n",
        ),
        (
            "a line break after the keyword",
            "    return await (\n        is_adult(30)\n    )\n",
        ),
    ] {
        assert_eq!(
            own_scope_calls(&format!("def age():\n{body}")).awaited,
            ["is_adult"],
            "{label}"
        );
    }

    // Constructed and awaited under another name: the call itself is not
    // awaited, and nothing is read of what the handler hands it to.
    let constructed =
        own_scope_calls("def age():\n    pending = is_adult(30)\n    return await pending\n");
    assert_eq!(constructed.callees, ["is_adult"]);
    assert!(constructed.awaited.is_empty());
    let gathered = own_scope_calls("def age():\n    return gather(is_adult(30))\n");
    assert_eq!(gathered.callees, ["gather", "is_adult"]);
    assert!(gathered.awaited.is_empty());

    // Text that ends with the keyword is not the keyword: a name, a
    // comment on the line above the call, a string beside it.
    for (label, source) in [
        ("a name", "def age():\n    return xawait (is_adult(30))\n"),
        (
            "a comment above",
            "def age():\n    # TODO await\n    return is_adult(30)\n",
        ),
        (
            "a string beside",
            "def age():\n    return \"await\" ((is_adult(30)))\n",
        ),
    ] {
        let calls = own_scope_calls(source);
        assert_eq!(calls.callees, ["is_adult"], "{label}");
        assert_eq!(calls.awaited, Vec::<String>::new(), "{label}");
    }

    // An awaited call inside a nested block is not the handler's call, nor
    // one inside a generator expression: each runs later. (A `lambda`
    // cannot hold an `await`: CPython refuses to compile it.)
    for (label, source) in [
        (
            "a nested function",
            "def age():\n    def unused():\n        return await is_adult(30)\n    return {}\n",
        ),
        (
            "a generator expression",
            "async def age():\n    rows = (await is_adult(value) for value in values)\n    return rows\n",
        ),
        (
            "an async nested function",
            "async def age():\n    async def later():\n        return await is_adult(30)\n    return later\n",
        ),
    ] {
        assert_eq!(own_scope_calls(source), OwnScopeCalls::default(), "{label}");
    }
    // The scope's own call of a name is not awaited because a generator
    // expression in it awaits another call of that name: that one runs
    // only when the generator is iterated.
    let mixed = own_scope_calls(
        "async def age():\n    rows = (await is_adult(value) for value in values)\n    return is_adult(30)\n",
    );
    assert_eq!(mixed.callees, ["is_adult"]);
    assert!(mixed.awaited.is_empty());
    // A list display runs where it is written: its awaited call is the
    // handler's own.
    let display = own_scope_calls(
        "async def age():\n    return [await is_adult(value) for value in values]\n",
    );
    assert_eq!(display.awaited, ["is_adult"]);
}

/// [`calls_opaque_attribute`] for the last function of `source`.
fn opaque(source: &str) -> Result<bool, String> {
    let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<opaque-test>") else {
        return Err(format!("did not parse: {source}"));
    };
    match module.body.last() {
        Some(Stmt::FunctionDef(function)) => {
            Ok(calls_opaque_attribute(&function.body, &function.args, &[]))
        }
        _ => Err(format!("no function: {source}")),
    }
}

/// #19513: a display of constants is no project object, and a lambda
/// parameter or comprehension target shadows a builtin only inside that
/// expression. Each fail-closed twin stays opaque.
#[test]
fn constant_displays_and_scoped_names_are_not_opaque() -> Result<(), String> {
    for (body, expected) in [
        ("    return {\"on\": False}.get(\"on\")", false),
        ("    return [1, (2, \"a\")].count(1)", false),
        (
            "    names = [max for max in [1]]\n    return max(x, 1)",
            false,
        ),
        ("    pick = lambda max: max\n    return max(x, 1)", false),
        ("    return [max(x) for max in [abs]]", true),
        ("    return sorted([x], key=lambda max: max(1))", true),
        ("    return {\"a\": x}.get(\"a\")", true),
        ("    return [*x].count(1)", true),
        ("    return [3, 1].sort(key=score)", true),
    ] {
        let source = format!("def f(x):\n{body}\n");
        assert_eq!(opaque(&source)?, expected, "{source}");
    }
    Ok(())
}

fn class_body(source: &str) -> Result<Vec<Stmt>, String> {
    let module = parse(source, Mode::Module, "<scope-binds-once>")
        .map_err(|error| format!("fixture must parse: {error}"))?;
    let Mod::Module(module) = module else {
        return Err("fixture must be a module".into());
    };
    let Some(Stmt::ClassDef(class)) = module.body.into_iter().next() else {
        return Err("fixture must define one class".into());
    };
    Ok(class.body)
}

#[test]
fn class_scope_binds_once_counts_def_and_class_body_assignment() -> Result<(), String> {
    let rebound = class_body(
        "class Target:\n    @classmethod\n    def make(cls):\n        return cls()\n    make = Rival\n",
    )?;
    if scope_binds_once(&rebound, "make") {
        return Err("a class-body rebound must not bind `make` once".into());
    }
    let single =
        class_body("class Target:\n    @classmethod\n    def make(cls):\n        return cls()\n")?;
    if !scope_binds_once(&single, "make") {
        return Err("a sole `def make` must bind `make` once".into());
    }
    Ok(())
}
