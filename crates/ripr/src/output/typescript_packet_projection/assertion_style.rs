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
    /// `node:test`'s test-context assertions (Node 22.2+), reached through
    /// the callback's context: `t.assert.strictEqual(x, y)` (#17407).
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
    let mut text = text.trim_start();
    // `await expect(p).rejects.toThrow()` and `return expect(..)` are still the
    // matcher's spelling; without this they fall back to the runner's style.
    for keyword in ["await ", "return "] {
        if let Some(rest) = text.strip_prefix(keyword) {
            text = rest.trim_start();
        }
    }
    if text.starts_with("assert.") || text.starts_with("assert(") {
        Some(AssertionStyle::NodeAssert)
    } else if text.starts_with("t.assert.") {
        // node:test's `TestContext.assert` is an object of `node:assert`
        // methods; AVA's `t.assert(value)` is a call and stays AVA (#17407).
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
        (AssertionStyle::NodeAssert, Matcher::ToThrow) => {
            format!("assert.throws(() => {value}, {})", throws_matcher(argument))
        }
        (AssertionStyle::NodeTestContext, Matcher::ToBe) => {
            format!("t.assert.strictEqual({value}, {argument})")
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) if argument.is_empty() => {
            format!("t.assert.throws(() => {value})")
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) => {
            format!(
                "t.assert.throws(() => {value}, {})",
                throws_matcher(argument)
            )
        }
        (AssertionStyle::Ava, Matcher::ToBe) => format!("t.is({value}, {argument})"),
        // AVA's expectation is an object (`{ instanceOf: E }`), not the
        // matcher's argument; name the throw without guessing its shape.
        (AssertionStyle::Ava, Matcher::ToThrow) => format!("t.throws(() => {value})"),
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

/// The `node:assert` `throws` expectation for a `toThrow(argument)`.
///
/// A string second argument to `assert.throws` is the failure *message*, not
/// an error matcher, so `assert.throws(fn, 'boom')` passes for any thrown
/// error. A pinned message is wrapped as `{ message: 'boom' }`; a class or a
/// RegExp is already a valid matcher and stays as written.
fn throws_matcher(argument: &str) -> String {
    if is_string_literal(argument) {
        format!("{{ message: {argument} }}")
    } else {
        argument.to_string()
    }
}

/// Whether `text` is one whole quoted string literal.
fn is_string_literal(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(open @ ('\'' | '"' | '`')) = chars.next() else {
        return false;
    };
    if text.len() < 2 || !text.ends_with(open) {
        return false;
    }
    // The opening quote must close only at the end.
    let inner = &text[1..text.len() - 1];
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == open {
            return false;
        }
    }
    !escaped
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
