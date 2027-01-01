//! Tests for spelling a TypeScript repair shape in the related test's own
//! assertion style (#17346).

use super::AssertionStyle::{self, Ava, Chai, Matcher, NodeAssert, NodeTestContext};
use crate::domain::ProbeFamily;

use super::{
    RejectionWait, RelatedCheck, changed_return_reads_structure, is_rejection_assertion,
    oracle_text_reads_structure, respell, respell_awaited, respell_beside, respell_rejection,
    style_of_assertion,
};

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
fn node_test_context_spells_through_t_assert() {
    // node:test has no `t.is`; its context exposes node:assert as `t.assert`.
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

#[test]
fn a_pinned_throw_message_stays_a_matcher_in_node_assert() {
    // A string second argument to `assert.throws` is the failure message and
    // would accept any thrown error; the pin must be an object matcher.
    assert_eq!(
        respell("expect(f(x)).toThrow('boom')", NodeAssert),
        "assert.throws(() => f(x), { message: 'boom' })"
    );
    assert_eq!(
        respell("expect(f(x)).toThrow(\"it's bad\")", NodeTestContext),
        "t.assert.throws(() => f(x), { message: \"it's bad\" })"
    );
    // A bare RegExp is matched against `Error: boom`, so an anchored pattern
    // that passes in Jest would fail.
    assert_eq!(
        respell("expect(f(x)).toThrow(/^boom$/)", NodeAssert),
        "assert.throws(() => f(x), { message: /^boom$/ })"
    );
    // An error class is already a valid matcher.
    assert_eq!(
        respell("expect(f(x)).toThrow(errors.ParseError)", NodeTestContext),
        "t.assert.throws(() => f(x), errors.ParseError)"
    );
}

#[test]
fn node_assert_throw_leaves_an_argument_that_may_be_a_message() {
    // Either may be a string at run time, which `assert.throws` would read as
    // the failure message and so accept any thrown error.
    for style in [NodeAssert, NodeTestContext] {
        for kept in [
            "expect(f(x)).toThrow('a' + b)",
            "expect(f(x)).toThrow(expectedError)",
            "expect(f(x)).toThrow(EXPECTED_MESSAGE)",
        ] {
            assert_eq!(respell(kept, style), kept, "{style:?} {kept}");
        }
    }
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
        "expect(parse(x)).toThrow(EXPECTED_MESSAGE)",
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
    assert_eq!(
        style_of_assertion("t.assert.strictEqual(clamp(1), 1)"),
        Some(NodeTestContext)
    );
    assert_eq!(
        style_of_assertion("t.assert.deepEqual(a, b)"),
        Some(NodeTestContext)
    );
    // AVA's truthy `t.assert(value)` is a call, not node:test's context object.
    assert_eq!(style_of_assertion("t.assert(ok(1))"), Some(Ava));
    assert_eq!(style_of_assertion("expect(x).to.equal(1)"), Some(Chai));
    assert_eq!(style_of_assertion("expect(x).not.to.equal(1)"), Some(Chai));
    assert_eq!(style_of_assertion("expect(x).toBe(1)"), Some(Matcher));
    // A leading `await` or `return` keeps the matcher spelling.
    assert_eq!(
        style_of_assertion("await expect(p).rejects.toThrow()"),
        Some(Matcher)
    );
    assert_eq!(
        style_of_assertion("return expect(x).toBe(1)"),
        Some(Matcher)
    );
    assert_eq!(style_of_assertion("strictEqual(x, 1)"), None);
}

#[test]
fn an_observed_function_is_not_wrapped_again() {
    // `() => () => parse(-1)` returns a function and never throws.
    for function in [
        "() => parse(-1)",
        "async () => parse(-1)",
        "async() => parse(-1)",
        "x => parse(x)",
        "(a, b = f(1)) => parse(a)",
        "function () { parse(-1); }",
        "async function run() { parse(-1); }",
        "(() => parse(-1))",
    ] {
        let shape = format!("expect({function}).toThrow(TypeError)");
        for (style, spelled) in [
            (NodeAssert, format!("assert.throws({function}, TypeError)")),
            (
                NodeTestContext,
                format!("t.assert.throws({function}, TypeError)"),
            ),
            (
                Ava,
                format!("t.throws({function}, {{ instanceOf: TypeError }})"),
            ),
            (Chai, format!("expect({function}).to.throw(TypeError)")),
        ] {
            assert_eq!(respell(&shape, style), spelled);
        }
        let bare = format!("expect({function}).toThrow()");
        assert_eq!(respell(&bare, Ava), format!("t.throws({function})"));
    }
    // A call that only takes or names a function still needs the wrapper.
    for call in [
        "parse(x => x)",
        "functionOf(1)",
        "asyncParse(1)",
        "(parse(x => x))",
        "(() => f)()",
    ] {
        let shape = format!("expect({call}).toThrow()");
        assert_eq!(respell(&shape, Ava), format!("t.throws(() => {call})"));
    }
}

#[test]
fn the_expected_placeholder_is_spelled_in_the_tests_own_style() {
    let shape = "expect(() => parse(-1)).toThrow(expected)";
    for (style, spelled) in [
        (NodeAssert, "assert.throws(() => parse(-1), expected)"),
        (
            NodeTestContext,
            "t.assert.throws(() => parse(-1), expected)",
        ),
        (Ava, "t.throws(() => parse(-1), expected)"),
        (Chai, "expect(() => parse(-1)).to.throw(expected)"),
    ] {
        assert_eq!(respell(shape, style), spelled);
    }
}

#[test]
fn a_rejection_test_gets_the_form_that_waits_for_the_promise() {
    let shape = "expect(parse(-1)).toThrow(TypeError)";
    for (style, spelled) in [
        (
            Ava,
            "await t.throwsAsync(() => parse(-1), { instanceOf: TypeError })",
        ),
        (
            NodeAssert,
            "await assert.rejects(() => parse(-1), TypeError)",
        ),
        (
            NodeTestContext,
            "await t.assert.rejects(() => parse(-1), TypeError)",
        ),
        (
            Matcher,
            "await expect(parse(-1)).rejects.toThrow(TypeError)",
        ),
        (Chai, "expect(() => parse(-1)).to.throw(TypeError)"),
    ] {
        assert_eq!(
            respell_rejection(shape, style, RejectionWait::Await),
            spelled
        );
    }
    assert_eq!(
        respell_rejection(
            "expect(async () => parse(-1)).toThrow()",
            Ava,
            RejectionWait::Await
        ),
        "await t.throwsAsync(async () => parse(-1))"
    );
    // An argument AVA cannot spell keeps the matcher, still waiting.
    assert_eq!(
        respell_rejection(
            "expect(parse(-1)).toThrow('neg')",
            Ava,
            RejectionWait::Await
        ),
        "await expect(parse(-1)).rejects.toThrow('neg')"
    );
    // Only a throw shape waits for a rejection.
    assert_eq!(
        respell_rejection("expect(f(1)).toBe(expected)", Ava, RejectionWait::Await),
        "t.is(f(1), expected)"
    );
}

/// A packet is pasted into the related test, so the Jest matcher keeps the
/// runner-completion form that is valid there: `return` in a block-bodied
/// callback, or the bare expression in an expression-bodied arrow.
#[test]
fn a_rejection_matcher_keeps_the_related_tests_completion_form() {
    let shape = "expect(parse(-1)).toThrow(TypeError)";
    assert_eq!(
        respell_rejection(shape, Matcher, RejectionWait::Return),
        "return expect(parse(-1)).rejects.toThrow(TypeError)"
    );
    assert_eq!(
        respell_rejection(shape, Matcher, RejectionWait::ImplicitReturn),
        "expect(parse(-1)).rejects.toThrow(TypeError)"
    );
}

#[test]
fn only_a_rejection_assertion_waits() {
    for waited in [
        "t.throwsAsync(...)",
        "await t.throwsAsync(() => parse(-1), { message: \"neg\" })",
        "assert.rejects(...)",
        "await t.assert.rejects(parse(-1))",
        "expect(...).rejects.toBe(...)",
        "await expect(...).rejects.toThrow(\"neg\")",
        "return expect(...).rejects.toThrow()",
    ] {
        assert!(is_rejection_assertion(waited), "{waited}");
    }
    for sync in [
        "t.throws(() => parse(-1))",
        "t.notThrowsAsync(...)",
        "assert.throws(() => parse(-1), TypeError)",
        "expect(...).toThrow()",
        "await expect(parse(1)).resolves.toBe(1)",
    ] {
        assert!(!is_rejection_assertion(sync), "{sync}");
    }
}

#[test]
fn an_async_owner_is_awaited_in_every_style() {
    let pending = |value: &str| match value {
        "load(50)" | "p" => Some(true),
        "result" | "result.total" => Some(false),
        _ => None,
    };
    let awaited =
        |shape: &str, style| respell_awaited(shape, style, RejectionWait::Await, None, pending);
    for (style, spelled) in [
        (Matcher, "expect(await load(50)).toBe(expected)"),
        (NodeAssert, "assert.strictEqual(await load(50), expected)"),
        (
            NodeTestContext,
            "t.assert.strictEqual(await load(50), expected)",
        ),
        (Ava, "t.is(await load(50), expected)"),
        (Chai, "expect(await load(50)).to.equal(expected)"),
    ] {
        assert_eq!(
            awaited("expect(load(50)).toBe(expected)", style).as_deref(),
            Some(spelled)
        );
    }
    assert_eq!(
        awaited("expect(p).toBe(expected)", Matcher).as_deref(),
        Some("expect(await p).toBe(expected)")
    );
    // A local that holds the settled value is not awaited again.
    assert_eq!(
        awaited("expect(result).toBe(expected)", Matcher).as_deref(),
        Some("expect(result).toBe(expected)")
    );
    assert_eq!(
        awaited("expect(() => load(50)).toThrow(TypeError)", Matcher).as_deref(),
        Some("await expect(() => load(50)).rejects.toThrow(TypeError)")
    );
    // The related assertion already waits.
    assert_eq!(
        awaited("expect(await load(50)).toBe(expected)", NodeAssert).as_deref(),
        Some("assert.strictEqual(await load(50), expected)")
    );
    // An object is never identical to a literal, so a test that compares
    // structures keeps its own check.
    for (style, oracle, spelled) in [
        (
            Matcher,
            "expect(load(50)).toEqual({ id: 1 })",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            Matcher,
            "expect(load(50)).toStrictEqual([1])",
            "expect(await load(50)).toStrictEqual(expected)",
        ),
        (
            Matcher,
            "await expect(load(50)).resolves.toMatchObject({ id: 1 })",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            Matcher,
            "await expect(load(50)).resolves.toHaveProperty('id', 1)",
            "expect(await load(50)).toEqual(expected)",
        ),
        (
            NodeAssert,
            "assert.partialDeepStrictEqual(await load(50), { id: 1 })",
            "assert.deepStrictEqual(await load(50), expected)",
        ),
        (
            Ava,
            "t.like(await load(50), { id: 1 })",
            "t.deepEqual(await load(50), expected)",
        ),
        (
            NodeAssert,
            "assert.deepStrictEqual(load(50), [1])",
            "assert.deepStrictEqual(await load(50), expected)",
        ),
        (
            NodeTestContext,
            "t.assert.deepEqual(load(50), [1])",
            "t.assert.deepStrictEqual(await load(50), expected)",
        ),
        (
            Ava,
            "t.deepEqual(load(50), [1])",
            "t.deepEqual(await load(50), expected)",
        ),
        (
            Chai,
            "expect(load(50)).to.deep.equal([1])",
            "expect(await load(50)).to.deep.equal(expected)",
        ),
        (
            Chai,
            "expect(load(50)).to.eql([1])",
            "expect(await load(50)).to.deep.equal(expected)",
        ),
        (
            Matcher,
            "expect(load(50)).toBe('ok')",
            "expect(await load(50)).toBe(expected)",
        ),
    ] {
        assert_eq!(
            respell_awaited(
                "expect(load(50)).toBe(expected)",
                style,
                RejectionWait::Await,
                Some(RelatedCheck {
                    text: oracle,
                    expected: None,
                    reads_a_structure: false
                }),
                pending
            )
            .as_deref(),
            Some(spelled),
            "{oracle}"
        );
    }
    // No awaited form is known to be right, so none is offered.
    for (shape, style) in [
        ("expect(JSON.stringify(load(50))).toBe(expected)", Matcher),
        ("expect(() => load(50)).toThrow(TypeError)", Chai),
        ("expect(await load(50)).toThrow(TypeError)", Matcher),
        ("expect(await render(load(50))).toBe(expected)", Matcher),
    ] {
        assert_eq!(awaited(shape, style), None, "{shape}");
    }
}

#[test]
fn a_structure_is_compared_as_one() {
    let shape = "expect(mk(1)).toBe(expected)";
    for (style, text, expected, spelled) in [
        (
            Matcher,
            "expect(...).toHaveLength(...)",
            Some("2"),
            "expect(mk(1)).toEqual(expected)",
        ),
        (
            Matcher,
            "expect(...).toMatchObject(...)",
            Some("{ a: 1 }"),
            "expect(mk(1)).toEqual(expected)",
        ),
        (
            Matcher,
            "expect(...).toStrictEqual(...)",
            Some("wanted"),
            "expect(mk(1)).toStrictEqual(expected)",
        ),
        (
            Matcher,
            "expect(...).toEqual(...)",
            None,
            "expect(mk(1)).toEqual(expected)",
        ),
        (
            NodeAssert,
            "assert.deepStrictEqual(...)",
            Some("[1, 2]"),
            "assert.deepStrictEqual(mk(1), expected)",
        ),
        (
            Ava,
            "t.deepEqual(...)",
            Some("{ a: 1, b: 2 }"),
            "t.deepEqual(mk(1), expected)",
        ),
        (
            Chai,
            "expect(...).to.eql(...)",
            Some("[1]"),
            "expect(mk(1)).to.deep.equal(expected)",
        ),
        (
            Chai,
            "expect(...).to.contain(...)",
            Some("1"),
            "expect(mk(1)).to.deep.equal(expected)",
        ),
        (
            Chai,
            "expect(...).to.includes(...)",
            Some("1"),
            "expect(mk(1)).to.deep.equal(expected)",
        ),
        (
            Chai,
            "expect(...).contains(...)",
            Some("1"),
            "expect(mk(1)).to.deep.equal(expected)",
        ),
        // `===` holds for no `NaN`, so Chai keeps its own deep check.
        (
            Chai,
            "expect(...).to.eql(...)",
            Some("0"),
            "expect(mk(1)).to.deep.equal(expected)",
        ),
        (
            Chai,
            "expect(...).to.equal(...)",
            Some("0"),
            "expect(mk(1)).to.equal(expected)",
        ),
        // A primitive has no structure, whatever the matcher.
        (
            Matcher,
            "expect(...).toEqual(...)",
            Some("3"),
            "expect(mk(1)).toBe(expected)",
        ),
        (
            Matcher,
            "expect(...).toStrictEqual(...)",
            Some("'a, b'"),
            "expect(mk(1)).toBe(expected)",
        ),
        (
            NodeAssert,
            "assert.deepStrictEqual(...)",
            Some("-3"),
            "assert.strictEqual(mk(1), expected)",
        ),
        (
            Matcher,
            "expect(...).toBe(...)",
            Some("3"),
            "expect(mk(1)).toBe(expected)",
        ),
    ] {
        let check = RelatedCheck {
            text,
            expected,
            reads_a_structure: false,
        };
        assert_eq!(
            respell_beside(shape, style, Some(check)),
            spelled,
            "{text} {expected:?}"
        );
    }
    assert_eq!(respell_beside(shape, Matcher, None), shape);
    for literal in ["1_000", "0x2", "10n", "-.5"] {
        let check = RelatedCheck {
            text: "assert.deepEqual(...)",
            expected: Some(literal),
            reads_a_structure: false,
        };
        assert_eq!(
            respell_beside(shape, NodeAssert, Some(check)),
            "assert.strictEqual(mk(1), expected)",
            "{literal}"
        );
    }
    let loose = RelatedCheck {
        text: "assert.deepEqual(...)",
        expected: Some("+2"),
        reads_a_structure: false,
    };
    assert_eq!(
        respell_beside(shape, NodeAssert, Some(loose)),
        "assert.deepStrictEqual(mk(1), expected)"
    );
    // The changed `return` builds an array, whatever the test checks.
    for (style, spelled) in [
        (Matcher, "expect(mk(1)).toEqual(expected)"),
        (NodeAssert, "assert.deepStrictEqual(mk(1), expected)"),
        (Ava, "t.deepEqual(mk(1), expected)"),
        (Chai, "expect(mk(1)).to.deep.equal(expected)"),
    ] {
        let check = RelatedCheck {
            text: "expect(...).toBeInstanceOf(...)",
            expected: None,
            reads_a_structure: true,
        };
        assert_eq!(respell_beside(shape, style, Some(check)), spelled);
    }
    // A throw check compares no value.
    let throws = "expect(() => mk(1)).toThrow(TypeError)";
    let check = RelatedCheck {
        text: "expect(...).toEqual(...)",
        expected: Some("[1]"),
        reads_a_structure: true,
    };
    assert_eq!(respell_beside(throws, Matcher, Some(check)), throws);
}

#[test]
fn changed_return_reads_structure_for_unambiguous_structure_lines() {
    for expression in [
        "    b: n + 2,",
        "return new Map([[n, n + 2]]);",
        "return Array.of(n, n + 2);",
        "return Object.assign({}, { a: n + 2 });",
        "return { a: n }",
        "return [n, n + 2]",
        "return Object.fromEntries([])",
    ] {
        let family = if expression.contains(':') && !expression.starts_with("return") {
            ProbeFamily::FieldConstruction
        } else {
            ProbeFamily::ReturnValue
        };
        assert!(
            changed_return_reads_structure(expression, &family),
            "{expression}"
        );
    }
    for expression in [
        "return out;",
        "return count",
        "return a === b;",
        "return `hi ${n}`;",
        "return a + \"x\";",
        "return !flag;",
        "return a > 0;",
    ] {
        assert!(
            !changed_return_reads_structure(expression, &ProbeFamily::ReturnValue),
            "{expression}"
        );
    }
    for expression in [
        "cart.dirty = false;",
        "text = value === null ? \"none\" : \"some\";",
    ] {
        assert!(
            !changed_return_reads_structure(expression, &ProbeFamily::FieldConstruction),
            "{expression}"
        );
    }
}

#[test]
fn type_check_implies_structural_equality_beside_ambiguous_returns() {
    let shape = "expect(mk(1)).toBe(expected)";
    let type_oracle = |style: AssertionStyle| RelatedCheck {
        text: match style {
            Chai => "expect(...).to.be.instanceof(Object)",
            _ => "expect(...).toBeInstanceOf(Object)",
        },
        expected: None,
        reads_a_structure: false,
    };
    for (style, spelled) in [
        (Matcher, "expect(mk(1)).toEqual(expected)"),
        (Chai, "expect(mk(1)).to.deep.equal(expected)"),
    ] {
        let check = type_oracle(style);
        assert_eq!(
            respell_beside(shape, style, Some(check)),
            spelled,
            "return out"
        );
    }
    for (style, spelled) in [
        (Matcher, "expect(mk(1)).toEqual(expected)"),
        (NodeAssert, "assert.deepStrictEqual(mk(1), expected)"),
        (Ava, "t.deepEqual(mk(1), expected)"),
        (Chai, "expect(mk(1)).to.deep.equal(expected)"),
    ] {
        let check = RelatedCheck {
            reads_a_structure: true,
            ..type_oracle(style)
        };
        assert_eq!(
            respell_beside(shape, style, Some(check)),
            spelled,
            "return new Map"
        );
    }
}

#[test]
fn primitive_returns_keep_identity_beside_primitive_checks() {
    let shape = "expect(load(1)).toBe(expected)";
    let greater = RelatedCheck {
        text: "expect(...).toBeGreaterThan(0)",
        expected: None,
        reads_a_structure: false,
    };
    for expression in [
        "return n + 2;",
        "return count",
        "return a === b;",
        "return `hi ${n}`;",
    ] {
        assert!(
            !changed_return_reads_structure(expression, &ProbeFamily::ReturnValue),
            "{expression}"
        );
        assert_eq!(
            respell_beside(shape, Matcher, Some(greater)),
            shape,
            "{expression}"
        );
    }
}

#[test]
fn oracle_text_reads_structure_recognizes_structural_matchers() {
    for text in [
        "expect(...).toContain(...)",
        "expect(...).toMatchObject(...)",
        "expect(...).toHaveProperty(...)",
        "expect(...).toStrictEqual(...)",
        "expect(...).toBeInstanceOf(...)",
        "assert.deepStrictEqual(...)",
        "t.deepEqual(...)",
        "expect(...).to.deep.equal(...)",
    ] {
        assert!(oracle_text_reads_structure(text), "{text}");
    }
    assert!(!oracle_text_reads_structure("expect(...).toBe(...)"));
}
