//! #21841: a tape or tap assertion whose own options hold `skip` or `todo`
//! can never fail the run, so it is no oracle. An object among the checked
//! values is data, not options.

use super::*;

const HEADERS: [(&str, &str); 2] = [
    ("test.cjs", "const test = require('tape');"),
    ("test.mjs", "import test from 'tape';"),
];

fn assertion_count(file: &str, header: &str, assertion: &str) -> Result<usize, String> {
    let source = format!("{header} test('x', (t) => {{ {assertion}; t.end(); }});");
    let tests = extract_tests(Path::new(file), &source);
    let [test] = tests.as_slice() else {
        return Err(format!("{source}: expected one test, got {tests:?}"));
    };
    Ok(test.assertions.len())
}

fn expect_count(assertion: &str, expected: usize) -> Result<(), String> {
    for (file, header) in HEADERS {
        let count = assertion_count(file, header, assertion)?;
        assert_eq!(count, expected, "{header} {assertion}");
    }
    Ok(())
}

#[test]
fn an_assertion_its_options_may_switch_off_is_no_oracle() -> Result<(), String> {
    for options in [
        "{ skip: true }",
        "{ todo: true }",
        "{ skip: 'later' }",
        "{ skip }",
        "{ skip: process.env.CI }",
        "{ 'skip': true }",
        "{ ['skip']: true }",
        "{ get skip() { return true; } }",
        "{ __proto__: { skip: true } }",
        "{ skip: false, todo: true }",
        "{ ...options }",
        "options",
        "options()",
        "...rest",
    ] {
        expect_count(&format!("t.equal(value(), 1, 'm', {options})"), 0)?;
    }
    for assertion in [
        "t.equal(value(), 1, { skip: true })",
        "t.equal(value(), 1, { todo: true })",
        "t.equal(value(), 1, ...rest)",
        "t.pass('m', { skip: true })",
        "t.fail('m', { todo: true })",
    ] {
        expect_count(assertion, 0)?;
    }
    for method in ["ok", "notOk", "true", "false", "assert"] {
        expect_count(&format!("t.{method}(value(), 'm', {{ skip: true }})"), 0)?;
        expect_count(&format!("t.{method}(value(), {{ skip: true }})"), 0)?;
    }
    for method in [
        "is",
        "equal",
        "strictEqual",
        "deepEqual",
        "not",
        "notEqual",
        "notStrictEqual",
        "notDeepEqual",
        "throws",
    ] {
        expect_count(&format!("t.{method}(value, 1, 'm', {{ skip: true }})"), 0)?;
    }
    Ok(())
}

#[test]
fn an_assertion_its_options_leave_on_keeps_its_oracle() -> Result<(), String> {
    for assertion in [
        "t.equal(value(), 1)",
        "t.equal(value(), 1, 'm')",
        "t.equal(value(), 1, message)",
        "t.equal(value(), 1, `m ${n}`)",
        "t.equal(value(), 1, 'm', undefined)",
        "t.equal(value(), 1, 'm', {})",
        "t.equal(value(), 1, 'm', { skip: false })",
        "t.equal(value(), 1, 'm', { skip: undefined, todo: false })",
        "t.equal(value(), 1, 'm', { message: 'n' })",
        "t.equal(value(), 1, { skip: false })",
        "t.deepEqual(value(), { skip: true })",
        "t.deepEqual(value(), { skip: true }, 'm')",
        "t.deepEqual({ skip: true }, value())",
        "t.ok({ skip: true }, 'm')",
    ] {
        expect_count(assertion, 1)?;
    }
    expect_count(
        "t.deepEqual(value(), { skip: true }, 'm', { skip: true })",
        0,
    )
}

#[test]
fn a_switched_off_registration_registers_no_test() {
    for (file, header) in HEADERS {
        for registration in [
            "test('x', { skip: true }, (t) => { t.equal(value(), 1); t.end(); });",
            "test('x', { todo: true }, (t) => { t.equal(value(), 1); t.end(); });",
            "test('x', { __proto__: { skip: true } }, (t) => { t.equal(value(), 1); t.end(); });",
            "test.skip('x', (t) => { t.equal(value(), 1); t.end(); });",
        ] {
            let source = format!("{header} {registration}");
            let tests = extract_tests(Path::new(file), &source);
            assert!(tests.is_empty(), "{source}: {tests:?}");
        }
    }
    let cast = "import test from 'tape'; test('x', { skip: true } as any, (t) => { t.equal(value(), 1); t.end(); });";
    let tests = extract_tests(Path::new("test.ts"), cast);
    assert!(tests.is_empty(), "{cast}: {tests:?}");
}
