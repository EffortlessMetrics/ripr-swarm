//! Tests for spelling a TypeScript repair shape in the related test's own
//! assertion style (#17346).

use super::AssertionStyle::{Ava, Chai, Matcher, NodeAssert, NodeTestContext};
use super::{respell, style_of_assertion};

#[test]
fn node_assert_spells_the_value_and_throw_shapes() {
    assert_eq!(
        respell("expect(clamp(10)).toBe(expected)", NodeAssert),
        "assert.strictEqual(clamp(10), expected)"
    );
    assert_eq!(
        respell("expect(parse(\"x)\")).toThrow(RangeError)", NodeAssert),
        "assert.throws(() => parse(\"x)\"), RangeError)"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow()", NodeAssert),
        "assert.throws(() => parse(x))"
    );
}

#[test]
fn node_assert_throw_keeps_only_arguments_it_reads_as_expectations() {
    // A string second argument is `assert.throws`' failure message, so
    // forwarding Jest's substring would check only that something throws.
    for style in [NodeAssert, NodeTestContext] {
        for kept in [
            "expect(parse(x)).toThrow('bad input')",
            "expect(parse(x)).toThrow(\"bad input\")",
            "expect(parse(x)).toThrow(expectedError)",
        ] {
            assert_eq!(respell(kept, style), kept, "{style:?} {kept}");
        }
    }
    assert_eq!(
        respell("expect(parse(x)).toThrow(/bad input/)", NodeAssert),
        "assert.throws(() => parse(x), /bad input/)"
    );
    assert_eq!(
        respell(
            "expect(parse(x)).toThrow(errors.ParseError)",
            NodeTestContext
        ),
        "t.assert.throws(() => parse(x), errors.ParseError)"
    );
}

#[test]
fn ava_and_chai_spell_their_own_forms() {
    assert_eq!(
        respell(
            "expect(clamp(/* boundary input for x == 10 */)).toBe(expected)",
            Ava
        ),
        "t.is(clamp(/* boundary input for x == 10 */), expected)"
    );
    // The expected error type survives: a bare `t.throws` would pass for a
    // RangeError as well as a TypeError.
    assert_eq!(
        respell("expect(parse(x)).toThrow(TypeError)", Ava),
        "t.throws(() => parse(x), { instanceOf: TypeError })"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow(errors.ParseError)", Ava),
        "t.throws(() => parse(x), { instanceOf: errors.ParseError })"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow(/bad input/i)", Ava),
        "t.throws(() => parse(x), { message: /bad input/i })"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow()", Ava),
        "t.throws(() => parse(x))"
    );
    // A string is a substring check in Jest but exact in AVA, and other
    // arguments have no AVA spelling here: left unchanged, never weakened.
    for kept in [
        "expect(parse(x)).toThrow('bad input')",
        "expect(parse(x)).toThrow(new TypeError('x'))",
        "expect(parse(x)).toThrow(expectedError)",
    ] {
        assert_eq!(respell(kept, Ava), kept, "{kept}");
    }
    assert_eq!(
        respell("expect(f([1, 2])).toBe(expected)", Chai),
        "expect(f([1, 2])).to.equal(expected)"
    );
    assert_eq!(
        respell("expect(f(1)).toThrow(TypeError)", Chai),
        "expect(() => f(1)).to.throw(TypeError)"
    );
}

#[test]
fn matcher_style_and_unrecognized_shapes_stay_unchanged() {
    let shape = "expect(clamp(10)).toBe(expected)";
    assert_eq!(respell(shape, Matcher), shape);
    // Not one whole matcher: left as built rather than half-translated.
    for odd in [
        "expect(a).toEqual(b)",
        "expect(a)).toBe((b)",
        "clamp(10) === expected",
        "expect().toBe(expected)",
    ] {
        assert_eq!(respell(odd, NodeAssert), odd, "{odd}");
    }
}

#[test]
fn the_related_assertion_names_its_style() {
    assert_eq!(
        style_of_assertion("assert.equal(clamp(20), 10)"),
        Some(NodeAssert)
    );
    assert_eq!(style_of_assertion("assert(ok(1))"), Some(NodeAssert));
    assert_eq!(style_of_assertion("t.is(clamp(20), 10)"), Some(Ava));
    assert_eq!(style_of_assertion("expect(x).to.equal(1)"), Some(Chai));
    assert_eq!(style_of_assertion("expect(x).not.to.equal(1)"), Some(Chai));
    assert_eq!(style_of_assertion("expect(x).toBe(1)"), Some(Matcher));
    assert_eq!(style_of_assertion("strictEqual(x, 1)"), None);
}

#[test]
fn a_node_test_context_assert_is_not_ava() {
    // #17407: `node:test` names its `TestContext` `t` as well.
    assert_eq!(
        style_of_assertion("t.assert.strictEqual(clamp(1), 1)"),
        Some(NodeTestContext)
    );
    // AVA's callable `t.assert(value)`, its other `t.*` and a
    // `t.assertion`-like name stay AVA.
    assert_eq!(style_of_assertion("t.assert(ok(1))"), Some(Ava));
    assert_eq!(style_of_assertion("t.is(clamp(1), 1)"), Some(Ava));
    assert_eq!(style_of_assertion("t.assertSomething(x)"), Some(Ava));
    assert_eq!(
        respell("expect(clamp(10)).toBe(expected)", NodeTestContext),
        "t.assert.strictEqual(clamp(10), expected)"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow(RangeError)", NodeTestContext),
        "t.assert.throws(() => parse(x), RangeError)"
    );
    assert_eq!(
        respell("expect(parse(x)).toThrow()", NodeTestContext),
        "t.assert.throws(() => parse(x))"
    );
}
