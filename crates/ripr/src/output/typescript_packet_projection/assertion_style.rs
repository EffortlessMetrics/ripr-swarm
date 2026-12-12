//! Spell a TypeScript repair shape in the related test's own assertion style
//! (#17346).
//!
//! Every target shape is built as a Jest/Vitest matcher
//! (`expect(clamp(10)).toBe(expected)`, `expect(parse(x)).toThrow(Err)`).
//! `node:test` has no `expect`, AVA asserts through `t`, and mocha suites
//! usually use `node:assert` or chai, so that spelling cannot be pasted into
//! their tests. The style comes first from the related test's own assertion
//! (the file the shape is pasted into), then from the detected runner; an
//! unknown style keeps the matcher spelling unchanged.

use crate::domain::Finding;

/// How the related test spells an assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AssertionStyle {
    /// Jest, Vitest and `bun:test`: `expect(x).toBe(y)`; kept as built.
    Matcher,
    /// `node:assert`: `assert.strictEqual(x, y)`.
    NodeAssert,
    /// `node:test`'s test-context assert (Node 22.2+):
    /// `t.assert.strictEqual(x, y)`. Its `t` has no AVA `t.is` (#17407).
    NodeTestContext,
    /// AVA: `t.is(x, y)`.
    Ava,
    /// chai: `expect(x).to.equal(y)`.
    Chai,
}

/// The style for `finding`'s related test, whose assertion is `oracle`.
pub(super) fn assertion_style(finding: &Finding, oracle: Option<&str>) -> AssertionStyle {
    if let Some(style) = oracle.and_then(style_of_assertion) {
        return style;
    }
    let runner = finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix("typescript_test_runner: "))
        .map(str::trim);
    match runner {
        // Both run tests that assert through the built-in module.
        Some("node_test" | "mocha") => AssertionStyle::NodeAssert,
        Some("ava") => AssertionStyle::Ava,
        _ => AssertionStyle::Matcher,
    }
}

fn style_of_assertion(text: &str) -> Option<AssertionStyle> {
    let text = text.trim_start();
    if text.starts_with("assert.") || text.starts_with("assert(") {
        Some(AssertionStyle::NodeAssert)
    } else if text.starts_with("t.assert.") {
        // #17407: `node:test` passes a `TestContext` named `t` too; its
        // assertions live under the `t.assert` object, so this is not AVA.
        // AVA's own `t.assert(value)` is a call and stays AVA below.
        Some(AssertionStyle::NodeTestContext)
    } else if text.starts_with("t.") {
        Some(AssertionStyle::Ava)
    } else if text.starts_with("expect(") {
        Some(if text.contains(").to.") || text.contains(").not.to.") {
            AssertionStyle::Chai
        } else {
            AssertionStyle::Matcher
        })
    } else {
        None
    }
}

/// `shape` respelled for `style`. A shape that is not one whole
/// `expect(<value>).toBe(..)` or `.toThrow(..)` matcher is returned unchanged.
pub(super) fn respell(shape: &str, style: AssertionStyle) -> String {
    if style == AssertionStyle::Matcher {
        return shape.to_string();
    }
    let Some((value, matcher, argument)) = matcher_parts(shape) else {
        return shape.to_string();
    };
    let argument = argument.trim();
    match (style, matcher) {
        (AssertionStyle::NodeAssert, Matcher::ToBe) => {
            format!("assert.strictEqual({value}, {argument})")
        }
        (AssertionStyle::NodeAssert, Matcher::ToThrow) if argument.is_empty() => {
            format!("assert.throws(() => {value})")
        }
        // `node:assert` reads a string second argument as the failure
        // message, not an expectation, so `assert.throws(f, 'text')` passes
        // for any error. Only a constructor or regex is forwarded.
        (AssertionStyle::NodeAssert, Matcher::ToThrow) => {
            if forwardable_throw_argument(argument) {
                format!("assert.throws(() => {value}, {argument})")
            } else {
                shape.to_string()
            }
        }
        (AssertionStyle::NodeTestContext, Matcher::ToBe) => {
            format!("t.assert.strictEqual({value}, {argument})")
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) if argument.is_empty() => {
            format!("t.assert.throws(() => {value})")
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) => {
            if forwardable_throw_argument(argument) {
                format!("t.assert.throws(() => {value}, {argument})")
            } else {
                shape.to_string()
            }
        }
        (AssertionStyle::Ava, Matcher::ToBe) => format!("t.is({value}, {argument})"),
        (AssertionStyle::Ava, Matcher::ToThrow) if argument.is_empty() => {
            format!("t.throws(() => {value})")
        }
        // AVA's expectation is an object, not the matcher's argument. Keep a
        // recognized error constructor (`{ instanceOf: E }`) or message
        // pattern (`{ message: /re/ }`); dropping it would suggest a throw
        // check that passes for the wrong error type too. Any other argument
        // (a string is a substring in Jest but an exact match in AVA) leaves
        // the shape unchanged rather than weaken it.
        (AssertionStyle::Ava, Matcher::ToThrow) => match ava_throw_expectation(argument) {
            Some(expectation) => format!("t.throws(() => {value}, {expectation})"),
            None => shape.to_string(),
        },
        (AssertionStyle::Chai, Matcher::ToBe) => format!("expect({value}).to.equal({argument})"),
        (AssertionStyle::Chai, Matcher::ToThrow) if argument.is_empty() => {
            format!("expect(() => {value}).to.throw()")
        }
        (AssertionStyle::Chai, Matcher::ToThrow) => {
            format!("expect(() => {value}).to.throw({argument})")
        }
        (AssertionStyle::Matcher, _) => shape.to_string(),
    }
}

/// Whether a Jest `toThrow` argument keeps its meaning as the second argument
/// of `node:assert`'s `throws`: an error constructor or a regex literal.
fn forwardable_throw_argument(argument: &str) -> bool {
    ava_throw_expectation(argument).is_some()
}

/// The AVA `t.throws` expectation object for a Jest `toThrow` argument, when
/// the argument is an error constructor name or a regex literal.
fn ava_throw_expectation(argument: &str) -> Option<String> {
    // `TypeError` or `errors.ParseError`: identifier segments, the last one
    // capitalized as a constructor is.
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    let is_constructor = argument.split('.').all(identifier)
        && argument
            .rsplit('.')
            .next()
            .and_then(|last| last.chars().next())
            .is_some_and(|first| first.is_ascii_uppercase());
    if is_constructor {
        return Some(format!("{{ instanceOf: {argument} }}"));
    }
    let is_regex = argument.len() > 2
        && argument.starts_with('/')
        && argument.rfind('/').is_some_and(|end| {
            end > 0 && argument[end + 1..].chars().all(|c| c.is_ascii_alphabetic())
        });
    is_regex.then(|| format!("{{ message: {argument} }}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Matcher {
    ToBe,
    ToThrow,
}

/// `expect(<value>).<matcher>(<argument>)` split at its last matcher call.
fn matcher_parts(shape: &str) -> Option<(&str, Matcher, &str)> {
    let rest = shape.trim().strip_prefix("expect(")?;
    let (at, matcher, open) = [(").toBe(", Matcher::ToBe), (").toThrow(", Matcher::ToThrow)]
        .into_iter()
        .filter_map(|(token, matcher)| rest.rfind(token).map(|at| (at, matcher, token.len())))
        .max_by_key(|(at, _, _)| *at)?;
    let value = &rest[..at];
    let argument = rest[at + open..].strip_suffix(')')?;
    // The value must close the `expect(` it opened, and the argument must not
    // carry another call chain.
    (balanced(value) && balanced(argument) && !value.trim().is_empty())
        .then_some((value, matcher, argument))
}

/// Whether `text`'s parentheses, brackets and braces outside string literals
/// close in order.
fn balanced(text: &str) -> bool {
    let mut stack = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' | '[' | '{' => stack.push(ch),
            ')' | ']' | '}' => {
                let expected = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.pop() != Some(expected) {
                    return false;
                }
            }
            _ => {}
        }
    }
    stack.is_empty() && quote.is_none()
}

#[cfg(test)]
#[path = "assertion_style_tests.rs"]
mod tests;
