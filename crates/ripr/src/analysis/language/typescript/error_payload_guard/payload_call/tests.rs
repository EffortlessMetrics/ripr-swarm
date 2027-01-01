use super::{PayloadCallReach::*, *};

fn test_with_body(body: &str) -> String {
    body.to_string()
}

#[test]
fn a_payload_wrapping_another_function_does_not_reach_the_owner() {
    let test = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nassert.throws(() => parseStrict(''), { message: 'invalid media type' })",
    );
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => parseStrict('')"),
        "parse",
        &[]
    ));
    // The owner named in the wrapped call reaches it.
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => parse('text')"),
        "parse",
        &[]
    ));
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => lib.parse('text')"),
        "parse",
        &[]
    ));
    // An unread actual argument is not established.
    assert!(!payload_call_may_reach_owner(&test, None, "parse", &[]));
}

#[test]
fn a_builtin_error_instance_payload_follows_the_same_owner_call_rule() {
    // #18876: the instance form of #18869's repro. The payload's own
    // callback must call the owner; a `new TypeError(...)` payload gets no
    // exemption from the rule that covers `{ message }` objects.
    let test = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nassert.throws(() => parseStrict(''), new TypeError('invalid media type'))",
    );
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => parseStrict('')"),
        "parse",
        &[]
    ));
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => parse('text')"),
        "parse",
        &[]
    ));
}

#[test]
fn a_test_that_never_names_the_owner_keeps_its_reading() {
    // Reach through another function or an alias is not read by this guard.
    let test = test_with_body("assert.throws(() => run(''), { message: 'bad' })");
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => run('')"),
        "parse",
        &[]
    ));
}

#[test]
fn a_local_callback_is_read_through_its_one_line_binding() {
    let reaches =
        |body: &str| payload_call_may_reach_owner(&test_with_body(body), Some("bad"), "parse", &[]);
    assert!(reaches(
        "parse('a/b')\nconst bad = () => parse('')\nassert.throws(bad, { message: 'x' })"
    ));
    assert!(!reaches(
        "parse('a/b')\nconst bad = () => parseStrict('')\nassert.throws(bad, { message: 'x' })"
    ));
    assert!(reaches(
        "parse('a/b')\nfunction bad () { parse('') }\nassert.throws(bad, { message: 'x' })"
    ));
    // Two bindings of the same name are not read.
    assert!(!reaches(
        "parse('a/b')\nlet bad = () => parse('')\nbad = () => other()\nlet bad = 1\nassert.throws(bad, { message: 'x' })"
    ));
    // A literal or comment naming the owner is not a call of it.
    assert!(!payload_call_may_reach_owner(
        &test_with_body("parse('a/b')\nassert.throws(() => other('parse'), { message: 'x' })"),
        Some("() => other('parse') // parse"),
        "parse",
        &[]
    ));
}

#[test]
fn a_local_callback_on_the_opening_line_is_read_through_its_binding() {
    let reaches =
        |body: &str| payload_call_may_reach_owner(&test_with_body(body), Some("bad"), "parse", &[]);
    assert!(reaches(
        "parse('a/b')\nit('x', () => { const bad = () => parse(''); assert.throws(bad, { message: 'x' }) })"
    ));
    assert!(reaches(
        "parse('a/b')\nit('x', () => { const bad: () => void = () => { parse(''); }; assert.throws(bad, { message: 'x' }) })"
    ));
    assert!(!reaches(
        "parse('a/b')\nit('x', () => { const bad = () => parseStrict(''); assert.throws(bad, { message: 'x' }) })"
    ));
    assert!(!reaches(
        "parse('a/b')\nit('x', () => { const bad = () => parse(''); const bad = () => parseStrict(''); assert.throws(bad, { message: 'x' }) })"
    ));
}

#[test]
fn a_typed_local_callback_is_read_through_its_initializer() {
    let reaches =
        |body: &str| payload_call_may_reach_owner(&test_with_body(body), Some("bad"), "parse", &[]);
    assert!(reaches(
        "parse('a/b')\nconst bad: () => void = () => { parse(''); };\nassert.throws(bad, { message: 'x' })"
    ));
    assert!(!reaches(
        "parse('a/b')\nconst bad: () => void = () => { parseStrict(''); };\nassert.throws(bad, { message: 'x' })"
    ));
    // An annotation with no initializer binds nothing to read.
    assert!(!reaches(
        "parse('a/b')\nlet bad: () => void;\nassert.throws(bad, { message: 'x' })"
    ));
}

#[test]
fn a_string_member_key_naming_the_owner_reaches_it() {
    let test = test_with_body(
        "assert.strictEqual(lib.parse('Text/HTML'), 'text/html')\nassert.throws(() => lib['parse'](''), { message: 'x' })",
    );
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => lib['parse']('')"),
        "parse",
        &[]
    ));
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => lib[\"parse\"]('')"),
        "parse",
        &[]
    ));
    // The owner's name passed as data is not a call of it.
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => other(['parse'])"),
        "parse",
        &[]
    ));
}

#[test]
fn a_direct_call_elsewhere_does_not_hide_an_aliased_payload_call() {
    // #19528: the test calls `parse` directly in one assertion and through
    // its import alias `parseHeader` in the payload.
    let test = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nassert.throws(() => parseHeader('text'), { message: 'invalid media type' })",
    );
    assert!(payload_call_may_reach_owner(
        &test,
        Some("() => parseHeader('text')"),
        "parse",
        &["parseHeader"]
    ));
    // Without the verified alias the same call is another function.
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => parseHeader('text')"),
        "parse",
        &[]
    ));
    // An alias names only itself: another function stays unread.
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => parseStrict('')"),
        "parse",
        &["parseHeader"]
    ));
    // An alias is a local binding: another object's member of that name is
    // not the alias.
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => other.parseHeader('text')"),
        "parse",
        &["parseHeader"]
    ));
    assert!(!payload_call_may_reach_owner(
        &test,
        Some("() => other?.parseHeader('text')"),
        "parse",
        &["parseHeader"]
    ));
    let member_bound = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nconst bad = () => other.parseHeader('text')\nassert.throws(bad, { message: 'invalid media type' })",
    );
    assert!(!payload_call_may_reach_owner(
        &member_bound,
        Some("bad"),
        "parse",
        &["parseHeader"]
    ));
    // A local bound to an aliased call reaches the owner too.
    let bound = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nconst bad = () => parseHeader('text')\nassert.throws(bad, { message: 'invalid media type' })",
    );
    assert!(payload_call_may_reach_owner(
        &bound,
        Some("bad"),
        "parse",
        &["parseHeader"]
    ));
}

#[test]
fn a_rejection_forwarding_chain_keeps_the_bound_owner_call() {
    // #19528 item 3: `.then(onFulfilled)` settles with the receiver's
    // rejection, so the payload still observes `parse`.
    let test = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nconst pending = parse('text')\nawait assert.rejects(pending.then(v => v), { message: 'invalid media type' })",
    );
    for observed in [
        "pending.then(v => v)",
        "pending.then((v) => { return f(v, 1) })",
        "pending .then(v => v)",
        "pending.then(v => v).then(w => w)",
    ] {
        assert!(
            payload_call_may_reach_owner(&test, Some(observed), "parse", &[]),
            "{observed}"
        );
    }
    // Handlers that see the rejection can replace it, and a `finally`
    // callback can throw or reject in its place.
    for observed in [
        "pending.finally(() => { throw new TypeError('invalid media type') })",
        "pending.finally(() => done())",
        "pending.then(v => v).finally(() => {})",
        "pending.then(...handlers)",
        "pending.then( ...handlers )",
        "pending.then(v => v, e => { throw new Error('other') })",
        "pending.catch(() => { throw new Error('other') })",
        "pending.then(v => v).catch(e => e)",
        "pending.then()",
        "pending.other(v => v)",
    ] {
        assert!(
            !payload_call_may_reach_owner(&test, Some(observed), "parse", &[]),
            "{observed}"
        );
    }
    // A local bound to another function stays unread behind the chain.
    let other = test_with_body(
        "assert.strictEqual(parse('Text/HTML'), 'text/html')\nconst pending = parseStrict('text')\nawait assert.rejects(pending.then(v => v), { message: 'invalid media type' })",
    );
    assert!(!payload_call_may_reach_owner(
        &other,
        Some("pending.then(v => v)"),
        "parse",
        &[]
    ));
}

#[test]
fn a_same_line_trailing_statement_does_not_pollute_the_local_initializer() {
    let reaches = |body: &str| {
        payload_call_reach_owner(&test_with_body(body), Some("bad"), "parse", &[], &|_| true)
    };
    assert!(matches!(
        reaches(
            "parse('a/b')\ntest('errors', () => { const bad = () => parseStrict(''); assert.throws(() => parse('')); assert.throws(bad, { message: 'empty' }); });"
        ),
        ConfirmedMiss
    ));
    assert!(matches!(
        reaches(
            "parse('a/b')\ntest('errors', () => { const bad = () => parse(''); assert.throws(() => parseStrict('')); assert.throws(bad, { message: 'empty' }); });"
        ),
        Reaches
    ));
}

#[test]
fn a_nested_binding_does_not_shadow_an_outer_local_used_outside_the_block() {
    let reaches = |body: &str| {
        payload_call_reach_owner(&test_with_body(body), Some("bad"), "parse", &[], &|_| true)
    };
    assert!(matches!(
        reaches(
            "parse('a/b')\nconst bad = () => parse('')\n{ const bad = () => parseStrict('') }\nassert.throws(bad, { message: 'x' })"
        ),
        Reaches
    ));
    assert!(matches!(
        reaches(
            "parse('a/b')\nconst bad = () => parseStrict('')\n{ const bad = () => parse('') }\nassert.throws(bad, { message: 'x' })"
        ),
        ConfirmedMiss
    ));
}

#[test]
fn a_multiline_local_initializer_is_unresolved_not_a_confirmed_miss() {
    let reach = payload_call_reach_owner(
        &test_with_body(
            "parse('a/b')\nconst bad = () =>\n  parse('')\nassert.throws(bad, { message: 'x' })",
        ),
        Some("bad"),
        "parse",
        &[],
        &|_| true,
    );
    assert!(matches!(reach, Unresolved));
}

#[test]
fn an_incomplete_arrow_initializer_on_one_line_is_unresolved() {
    let reach = |body: &str| {
        payload_call_reach_owner(&test_with_body(body), Some("bad"), "parse", &[], &|_| true)
    };
    assert!(matches!(
        reach("parse('a/b')\nconst bad = () =>\nassert.throws(bad, { message: 'x' })"),
        Unresolved
    ));
    assert!(matches!(
        reach("parse('a/b')\nconst bad = () => {\nassert.throws(bad, { message: 'x' })"),
        Unresolved
    ));
}

#[test]
fn an_opaque_member_or_bind_callback_is_unresolved_not_a_confirmed_miss() {
    let body = test_with_body(
        "parse('a/b')\nconst fn = () => other()\nassert.throws(helpers.run, { message: 'x' })",
    );
    for observed in ["helpers.run", "this.fn", "cases[0].fn", "fn.bind(null, x)"] {
        assert!(
            matches!(
                payload_call_reach_owner(&body, Some(observed), "parse", &[], &|_| true),
                Unresolved
            ),
            "{observed}"
        );
    }
    assert!(matches!(
        payload_call_reach_owner(&body, Some("() => other()"), "parse", &[], &|_| true),
        ConfirmedMiss
    ));
    assert!(matches!(
        payload_call_reach_owner(
            &test_with_body(
                "parse('a/b')\nawait assert.rejects(pending.catch(() => parseStrict('')), { message: 'x' })"
            ),
            Some("pending.catch(() => parseStrict(''))"),
            "parse",
            &[],
            &|_| true
        ),
        ConfirmedMiss
    ));
}

#[test]
fn a_reference_whose_name_starts_with_function_is_unresolved() {
    let reach = |observed: &str| {
        payload_call_reach_owner(
            &test_with_body(&format!(
                "parse('a/b')\nassert.throws({observed}, {{ message: 'x' }})"
            )),
            Some(observed),
            "parse",
            &[],
            &|_| true,
        )
    };
    for observed in [
        "functions.run",
        "functionUnderTest()",
        "functionRunner.bind(x)",
        "function$.run",
        "async_functions.run",
        "pending.catch(functions.handle)",
    ] {
        assert!(matches!(reach(observed), Unresolved), "{observed}");
    }
    for observed in [
        "function () { other() }",
        "function(){ other() }",
        "function* () { other() }",
        "function*() { other() }",
        "function named() { other() }",
        "async function () { other() }",
        "async  function() { other() }",
        "async\nfunction () { other() }",
        "async () => other()",
    ] {
        assert!(matches!(reach(observed), ConfirmedMiss), "{observed}");
    }
}

#[test]
fn a_local_bound_to_an_unread_reference_is_unresolved() {
    let reach = |initializer: &str| {
        payload_call_reach_owner(
            &test_with_body(&format!(
                "parse('a/b')\nconst bad = {initializer}\nassert.throws(bad, {{ message: 'x' }})"
            )),
            Some("bad"),
            "parse",
            &[],
            &|_| true,
        )
    };
    for initializer in ["helpers.run", "functions.run", "other.bind(null, 'x')"] {
        assert!(matches!(reach(initializer), Unresolved), "{initializer}");
    }
    assert!(matches!(reach("() => other()"), ConfirmedMiss));
    assert!(matches!(reach("function () { other() }"), ConfirmedMiss));
}

#[test]
fn a_masked_comment_does_not_make_the_callback_reach_the_owner() {
    assert!(matches!(
        payload_call_reach_owner(
            &test_with_body(
                "parse('a/b')\nconst bad = () => { /* parse */ parseStrict(''); }\nassert.throws(bad, { message: 'x' })",
            ),
            Some("bad"),
            "parse",
            &[],
            &|_| true
        ),
        ConfirmedMiss
    ));
}

/// The reading of `body`'s `assert.throws(bad, ..)` when only `parseStrict`
/// and `parse` are imports.
fn read_bad(body: &str) -> PayloadCallReach {
    payload_call_reach_owner(body, Some("bad"), "parse", &[], &|name| {
        ["parse", "parseStrict"].contains(&name)
    })
}

#[test]
fn a_callback_that_continues_below_its_binding_line_reaches_an_owner_it_already_names() {
    for binding in [
        "const bad = () => parse([\n''\n].join(''))",
        "const bad = () => { parse('')\n}",
        "function bad () { parse('')\n}",
        "const bad = parse([\n''\n].join(''))",
        "const bad = () => lib['parse']([\n''\n].join(''))",
    ] {
        let body = format!("parse('a/b')\n{binding}\nassert.throws(bad, {{ message: 'x' }})");
        assert!(matches!(read_bad(&body), Reaches), "{body}");
    }
    // The visible part names no owner, so the rest may.
    for binding in [
        "const bad = () => parseStrict([\n''\n].join(''))",
        "const bad = () => {\nparse('')\n}",
        "function bad () { parseStrict('')\n}",
        "function bad ()\n{ parseStrict('') }",
    ] {
        let body = format!("parse('a/b')\n{binding}\nassert.throws(bad, {{ message: 'x' }})");
        assert!(matches!(read_bad(&body), Unresolved), "{body}");
    }
}

#[test]
fn a_local_written_again_is_unresolved() {
    for body in [
        "parse('a/b'); let bad = () => parse(''); bad = () => parseStrict(''); assert.throws(bad, { message: 'x' })",
        "parse('a/b')\nlet bad = () => parse('')\nbad = () => parseStrict('')\nassert.throws(bad, { message: 'x' })",
        "parse('a/b')\nlet bad = () => parse('')\nif (a) { bad = () => parseStrict('') }\nassert.throws(bad, { message: 'x' })",
        "parse('a/b')\nlet bad = () => parseStrict('')\nbad = () => parse('')\nassert.throws(bad, { message: 'x' })",
    ] {
        assert!(matches!(read_bad(body), Unresolved), "{body}");
    }
    // Controls: one value, one line; another local's write, or a property of
    // the same name, is no write of this one.
    for body in [
        "parse('a/b'); let bad = () => parse(''); assert.throws(bad, { message: 'x' })",
        "parse('a/b')\nlet bad = () => parse('')\nlet n = 0\nn = 1\nassert.throws(bad, { message: 'x' })",
        "parse('a/b')\nconst bad = () => parse('')\nseen.bad = 1\nassert.throws(bad, { message: 'x' })",
        "parse('a/b'); const a = '', bad = () => parse(a); assert.throws(bad, { message: 'x' })",
    ] {
        assert!(matches!(read_bad(body), Reaches), "{body}");
    }
}

#[test]
fn a_callback_that_uses_a_name_declared_in_the_test_or_its_file_is_unresolved() {
    let inline = |prelude: &str, observed: &str| {
        payload_call_reach_owner(
            &format!("parse('a/b')\n{prelude}\nassert.throws({observed}, {{ message: 'x' }})"),
            Some(observed),
            "parse",
            &[],
            &|name| ["parse", "parseStrict", "lib"].contains(&name),
        )
    };
    let run = "const run = () => parse('')";
    assert!(matches!(inline(run, "() => run()"), Unresolved));
    assert!(matches!(inline(run, "() => { run() }"), Unresolved));
    assert!(matches!(
        inline(run, "() => parseStrict(run())"),
        Unresolved
    ));
    assert!(matches!(
        inline(run, "() => parseStrict(...run())"),
        Unresolved
    ));
    assert!(matches!(
        inline(run, "() => parseStrict({ run })"),
        Unresolved
    ));
    // Declared by the test file, outside the body.
    assert!(matches!(inline("", "() => runInFile('')"), Unresolved));
    // An import the test redeclares.
    assert!(matches!(
        inline("const parseStrict = () => lib()", "() => parseStrict('')"),
        Unresolved
    ));
    // A handler that replaces the rejection of a local promise is all the
    // assertion sees; one that lets it through is not.
    let pending = "const pending = parse('')";
    for (observed, missed) in [
        ("pending.catch(() => parseStrict(''))", true),
        ("pending.finally(() => { throw new TypeError('x') })", true),
        ("pending.catch(() => run())", false),
        ("pending.catch(e => { throw e })", false),
        ("pending.catch(() => pending)", false),
        ("pending.finally(() => parseStrict(''))", false),
        ("pending.finally(() => { parseStrict('') })", false),
    ] {
        assert_eq!(
            matches!(inline(pending, observed), ConfirmedMiss),
            missed,
            "{observed}"
        );
    }
    assert!(matches!(
        read_bad(&format!(
            "parse('a/b')\n{run}\nconst bad = () => run()\nassert.throws(bad, {{ message: 'x' }})"
        )),
        Unresolved
    ));
    // Controls: only imports and globals, with members, keys and literals.
    for observed in [
        "() => parseStrict('')",
        "() => lib.run('')",
        "() => parseStrict({ run: 1 })",
        "() => { return new Error(String(parseStrict('run'))) }",
        "async function run () { await parseStrict('') }",
    ] {
        assert!(matches!(inline(run, observed), ConfirmedMiss), "{observed}");
    }
}
