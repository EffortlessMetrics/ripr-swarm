use super::*;

fn owner(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn another_function_alone_is_another_call() {
    let parse = owner(&["parse"]);
    assert!(observes_only_other_calls("() => parseStrict('')", &parse));
    assert!(observes_only_other_calls(
        "async () => { await other.load('parse(') }",
        &parse
    ));
}

#[test]
fn an_owner_call_anywhere_keeps_the_reading() {
    let parse = owner(&["parse", "p"]);
    assert!(!observes_only_other_calls("() => parse('')", &parse));
    assert!(!observes_only_other_calls(
        "() => lib.parse(build(''))",
        &parse
    ));
    assert!(!observes_only_other_calls("() => p ('')", &parse));
    assert!(!observes_only_other_calls(
        "async function () { return await parse('') }",
        &parse
    ));
}

#[test]
fn a_test_body_calls_the_owner_only_by_a_call() {
    let parse = owner(&["parse"]);
    assert!(calls_any("assert.strictEqual(parse('a'), 'a')", &parse));
    assert!(!calls_any(
        "const parse2 = require('./x'); parse2('a')",
        &parse
    ));
    assert!(!calls_any("t.equal('parse(', 'x')", &parse));
}

#[test]
fn the_owner_used_as_a_value_keeps_the_reading() {
    // Review rows on #18996: each of these throws from `parse` itself.
    let parse = owner(&["parse"]);
    assert!(!observes_only_other_calls("parse.bind(null, 'x')", &parse));
    assert!(!observes_only_other_calls(
        "() => parse.call(null, 'x')",
        &parse
    ));
    assert!(!observes_only_other_calls("() => ['x'].map(parse)", &parse));
    assert!(!observes_only_other_calls(
        "() => apply(parse, 'x')",
        &parse
    ));
    // A name inside a string is not a use.
    assert!(observes_only_other_calls(
        "() => apply('parse', 'x')",
        &parse
    ));
}

#[test]
fn a_shape_without_a_call_keeps_the_reading() {
    let parse = owner(&["parse"]);
    assert!(!observes_only_other_calls("parse", &parse));
    assert!(!observes_only_other_calls("promise", &parse));
    assert!(!observes_only_other_calls("async () => {}", &parse));
}
