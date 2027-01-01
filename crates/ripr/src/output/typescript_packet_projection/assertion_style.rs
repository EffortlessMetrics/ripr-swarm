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

use crate::domain::{Finding, ProbeFamily};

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
    for keyword in ["return ", "await "] {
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
    let thunk = || throwing_function(value);
    match (style, matcher) {
        (AssertionStyle::NodeAssert, Matcher::ToBe) => {
            format!("assert.strictEqual({value}, {argument})")
        }
        (AssertionStyle::NodeAssert, Matcher::ToThrow) if argument.is_empty() => {
            format!("assert.throws({})", thunk())
        }
        (AssertionStyle::NodeAssert, Matcher::ToThrow) => match node_throws_matcher(argument) {
            Some(expectation) => format!("assert.throws({}, {expectation})", thunk()),
            None => shape.to_string(),
        },
        (AssertionStyle::NodeTestContext, Matcher::ToBe) => {
            format!("t.assert.strictEqual({value}, {argument})")
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) if argument.is_empty() => {
            format!("t.assert.throws({})", thunk())
        }
        (AssertionStyle::NodeTestContext, Matcher::ToThrow) => {
            match node_throws_matcher(argument) {
                Some(expectation) => format!("t.assert.throws({}, {expectation})", thunk()),
                None => shape.to_string(),
            }
        }
        (AssertionStyle::Ava, Matcher::ToBe) => format!("t.is({value}, {argument})"),
        (AssertionStyle::Ava, Matcher::ToThrow) if argument.is_empty() => {
            format!("t.throws({})", thunk())
        }
        // AVA's expectation is an object, not the matcher's argument. Keep a
        // recognized error constructor (`{ instanceOf: E }`) or message
        // pattern (`{ message: /re/ }`); dropping it would suggest a throw
        // check that passes for the wrong error type too. Any other argument
        // (a string is a substring in Jest but an exact match in AVA) leaves
        // the shape unchanged rather than weaken it.
        (AssertionStyle::Ava, Matcher::ToThrow) => match ava_throw_expectation(argument) {
            Some(expectation) => format!("t.throws({}, {expectation})", thunk()),
            None => shape.to_string(),
        },
        (AssertionStyle::Chai, Matcher::ToBe) => format!("expect({value}).to.equal({argument})"),
        (AssertionStyle::Chai, Matcher::ToThrow) if argument.is_empty() => {
            format!("expect({}).to.throw()", thunk())
        }
        (AssertionStyle::Chai, Matcher::ToThrow) => {
            format!("expect({}).to.throw({argument})", thunk())
        }
        (AssertionStyle::Matcher, _) => shape.to_string(),
    }
}

/// `shape` respelled for `style` beside the related assertion `oracle`: a value
/// that the test reads as a structure is compared as one (#20864).
pub(super) fn respell_beside(
    shape: &str,
    style: AssertionStyle,
    oracle: Option<RelatedCheck<'_>>,
) -> String {
    match matcher_parts(shape) {
        Some((value, Matcher::ToBe, argument)) => {
            structural_equality(value, argument, style, oracle)
        }
        _ => None,
    }
    .unwrap_or_else(|| respell(shape, style))
}

/// How the related Jest/Vitest test hands the rejection matcher to its runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RejectionWait {
    /// `await expect(...)` in an async callback.
    Await,
    /// `return expect(...)` in a block-bodied callback.
    Return,
    /// The whole expression in an expression-bodied arrow.
    ImplicitReturn,
}

impl RejectionWait {
    /// The form the analyzer recorded for the targeted test. `unavailable`
    /// and any other value name none.
    pub(super) fn from_evidence(form: &str) -> Option<Self> {
        match form {
            "await" => Some(Self::Await),
            "return" => Some(Self::Return),
            "expression" => Some(Self::ImplicitReturn),
            _ => None,
        }
    }
}

/// Whether the related assertion waits for a rejected promise
/// (`t.throwsAsync(..)`, `assert.rejects(..)`, `expect(p).rejects..`).
///
/// A synchronous throw check on such a call always fails: the call returns a
/// promise and throws nothing.
pub(super) fn is_rejection_assertion(text: &str) -> bool {
    let mut text = text.trim_start();
    for keyword in ["return ", "await "] {
        if let Some(rest) = text.strip_prefix(keyword) {
            text = rest.trim_start();
        }
    }
    ["t.throwsAsync(", "assert.rejects(", "t.assert.rejects("]
        .iter()
        .any(|call| text.starts_with(call))
        || (text.starts_with("expect(") && text.contains(").rejects."))
}

/// Whether a suggested `shape` is a check that has to be waited for.
pub(super) fn contains_rejection_check(shape: &str) -> bool {
    [").rejects.", "assert.rejects(", "throwsAsync("]
        .iter()
        .any(|check| shape.contains(check))
}

/// `shape` respelled for `style` in a test that waits for a rejection. Every
/// library keeps the related test's own runner-completion form so
/// the packet stays paste-ready; a rejection nobody hands to the runner checks
/// nothing. Only a throw shape changes; chai has no rejection form of its own
/// and keeps the synchronous one.
pub(super) fn respell_rejection(shape: &str, style: AssertionStyle, wait: RejectionWait) -> String {
    let spelled = respell(shape, style);
    let Some((value, Matcher::ToThrow, argument)) = matcher_parts(shape) else {
        return spelled;
    };
    let renamed = match style {
        AssertionStyle::NodeAssert => Some(("assert.throws(", "assert.rejects(")),
        AssertionStyle::NodeTestContext => Some(("t.assert.throws(", "t.assert.rejects(")),
        AssertionStyle::Ava => Some(("t.throws(", "t.throwsAsync(")),
        AssertionStyle::Matcher => None,
        AssertionStyle::Chai => return spelled,
    };
    let waiting = renamed
        .and_then(|(sync, waiting)| {
            let rest = spelled.strip_prefix(sync)?;
            Some(format!("await {waiting}{rest}"))
        })
        // The matcher's own spelling, or an argument `respell` left in it.
        .unwrap_or_else(|| format!("await expect({value}).rejects.toThrow({argument})"));
    match wait {
        RejectionWait::Await => waiting,
        RejectionWait::Return => {
            if let Some(rest) = waiting.strip_prefix("await ") {
                format!("return {rest}")
            } else {
                waiting
            }
        }
        RejectionWait::ImplicitReturn => {
            if let Some(rest) = waiting.strip_prefix("await ") {
                rest.to_string()
            } else {
                waiting
            }
        }
    }
}

/// `shape` respelled for `style` when the value it asserts comes from an
/// `async` function (#21887). `expect(load(50)).toBe(expected)` compares the
/// promise and never holds, so the call is awaited inside the assertion,
/// which every library here can spell: `expect(await load(50)).toBe(expected)`,
/// `assert.strictEqual(await load(50), expected)`. `pending` says whether a
/// value holds the promise; a local that holds the settled value (`result`)
/// stays as written, and an undecided one yields `None`. A test that compares
/// structures (`oracle`) keeps doing so. `None` when no awaited form is known
/// to be right: chai has no rejection assertion of its own, and a call around or
/// beside the owner's (`JSON.stringify(load(50))`) is not one promise.
pub(super) fn respell_awaited(
    shape: &str,
    style: AssertionStyle,
    wait: RejectionWait,
    oracle: Option<RelatedCheck<'_>>,
    pending: impl Fn(&str) -> Option<bool>,
) -> Option<String> {
    let (value, matcher, argument) = matcher_parts(shape)?;
    let equal = |value: &str| {
        structural_equality(value, argument, style, oracle)
            .unwrap_or_else(|| respell(&format!("expect({value}).toBe({argument})"), style))
    };
    match matcher {
        // `await load(50)` inside a throw check settles before the check.
        Matcher::ToThrow => (style != AssertionStyle::Chai && !value.contains("await "))
            .then(|| respell_rejection(shape, style, wait)),
        Matcher::ToBe => {
            let value = value.trim();
            // The related assertion already waits.
            if let Some(call) = value.strip_prefix("await ") {
                return (pending(call.trim_start())? && !call.contains("await "))
                    .then(|| equal(value));
            }
            match pending(value)? {
                true => Some(equal(&format!("await {value}"))),
                false => value
                    .chars()
                    .all(|c| is_identifier_char(c) || c == '.')
                    .then(|| equal(value)),
            }
        }
    }
}

/// The equality check of `value` in the structural form that the related
/// assertion `oracle` uses, or `None` when it compares by identity. `toBe` and
/// `strictEqual` fail for every array or object literal. A check of one part
/// (`toMatchObject`, `toHaveLength`) becomes the check of the whole. A
/// structural matcher given a primitive literal (`toEqual(3)`) compares
/// nothing structural.
fn structural_equality(
    value: &str,
    argument: &str,
    style: AssertionStyle,
    oracle: Option<RelatedCheck<'_>>,
) -> Option<String> {
    // Chai's `equal` is `===`, which no `NaN` passes, so its deep check stays.
    let check =
        oracle.filter(|check| style == AssertionStyle::Chai || !check.compares_a_primitive())?;
    let named = |names: &[&'static str]| {
        names
            .iter()
            .copied()
            .find(|name| check.text.contains(&format!(".{name}(")))
    };
    let type_checks: &[&str] = match style {
        AssertionStyle::Matcher => &["toBeInstanceOf"],
        // `expect(x).to.be.instanceof(Foo)` and older `.instanceof(` spellings.
        AssertionStyle::Chai => &["instanceof"],
        AssertionStyle::NodeAssert | AssertionStyle::NodeTestContext | AssertionStyle::Ava => &[],
    };
    // The structural checks the library has, which the suggestion keeps; the
    // partial ones; and the one that stands in for those.
    let (whole, partial, usual): (&[&'static str], &[&'static str], _) = match style {
        AssertionStyle::Matcher => (
            &["toStrictEqual", "toEqual"],
            &[
                "toMatchObject",
                "toHaveProperty",
                "toHaveLength",
                "toContain",
                "toContainEqual",
            ],
            "toEqual",
        ),
        AssertionStyle::NodeAssert | AssertionStyle::NodeTestContext => (
            // The loose `deepEqual` takes `'2'` for `2`, so an edit of the type
            // would pass it.
            &["deepStrictEqual"],
            &["deepEqual", "partialDeepStrictEqual"],
            "deepStrictEqual",
        ),
        AssertionStyle::Ava => (&["deepEqual"], &["like"], "deepEqual"),
        AssertionStyle::Chai => (
            &[],
            &[
                "eql", "eqls", "property", "include", "includes", "contain", "contains", "members",
                "lengthOf",
            ],
            "deep.equal",
        ),
    };
    let equality = named(whole).or_else(|| {
        (check.reads_a_structure
            || named(partial).is_some()
            || named(type_checks).is_some()
            || check.text.contains(".deep."))
        .then_some(usual)
    })?;
    Some(match style {
        AssertionStyle::Matcher => format!("expect({value}).{equality}({argument})"),
        AssertionStyle::NodeAssert => format!("assert.{equality}({value}, {argument})"),
        AssertionStyle::NodeTestContext => format!("t.assert.{equality}({value}, {argument})"),
        AssertionStyle::Ava => format!("t.{equality}({value}, {argument})"),
        AssertionStyle::Chai => format!("expect({value}).to.{equality}({argument})"),
    })
}

/// Whether the changed owner line returns or builds a non-primitive value, so
/// the suggestion beside a structural, partial or type check uses structural
/// equality (#20864, #22301).
pub(super) fn changed_return_reads_structure(expression: &str, family: &ProbeFamily) -> bool {
    let trimmed = expression.trim_start();
    if matches!(family, ProbeFamily::FieldConstruction) {
        return changed_object_field_line(trimmed) || multiline_return_continuation_line(trimmed);
    }
    if let Some(expr) = one_line_return_expression(trimmed) {
        return return_expression_builds_structure(expr);
    }
    if changed_object_field_line(trimmed) {
        return true;
    }
    multiline_return_continuation_line(trimmed)
}

/// The expression of a one-line `return <expression>` (semicolon optional).
fn one_line_return_expression(line_text: &str) -> Option<&str> {
    let expression = line_text.trim().strip_prefix("return ")?.trim_end();
    let expression = expression.strip_suffix(';').unwrap_or(expression).trim();
    (!expression.is_empty()).then_some(expression)
}

fn unwrap_outer_parens(mut expr: &str) -> &str {
    loop {
        expr = expr.trim();
        let Some(inner) = expr
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            .filter(|inner| balanced(inner))
        else {
            break expr;
        };
        expr = inner;
    }
}

fn return_expression_builds_structure(expr: &str) -> bool {
    let expr = unwrap_outer_parens(expr);
    if expr.starts_with('{') || expr.starts_with('[') {
        return true;
    }
    if expr.starts_with("new ") {
        return true;
    }
    if expr.starts_with("Array.")
        || expr.starts_with("Object.")
        || expr.starts_with("Map.")
        || expr.starts_with("Set.")
    {
        return true;
    }
    if matches!(expr, "true" | "false" | "null" | "undefined") {
        return false;
    }
    if is_string_literal(expr) || is_number_literal(expr) {
        return false;
    }
    if is_simple_numeric_expression(expr) {
        return false;
    }
    false
}

/// A `key: value` line inside a multi-line returned object literal.
fn changed_object_field_line(line: &str) -> bool {
    let line = line.trim().trim_end_matches(',');
    let Some((key, value)) = line.split_once(':') else {
        return false;
    };
    let (key, value) = (key.trim(), value.trim());
    if key.is_empty() || value.is_empty() {
        return false;
    }
    is_plain_identifier(key) || is_string_literal(key)
}

/// A continuation line of a multi-line `return` argument (array or similar).
fn multiline_return_continuation_line(line: &str) -> bool {
    let line = line.trim();
    if !line.ends_with(',') {
        return false;
    }
    if line.starts_with("return ") {
        return false;
    }
    let first = line
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or_default();
    if matches!(
        first,
        "if" | "for" | "while" | "switch" | "const" | "let" | "var" | "throw" | "return"
    ) {
        return false;
    }
    if line.contains(':') {
        return changed_object_field_line(line);
    }
    true
}

fn is_plain_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// Arithmetic without calls or member access: `n + 2`, `-a * 3`.
fn is_simple_numeric_expression(expr: &str) -> bool {
    !expr.is_empty()
        && expr.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '$' | '+' | '-' | '*' | '/' | '%' | '(' | ')' | ' ')
        })
}

/// The related test's own assertion.
#[derive(Clone, Copy, Debug)]
pub(super) struct RelatedCheck<'a> {
    /// Its text; the arguments may be left out (`expect(...).toEqual(...)`).
    pub(super) text: &'a str,
    /// The expected value as written, where it is known.
    pub(super) expected: Option<&'a str>,
    /// Whether the shape compares a call of a function whose changed `return`
    /// builds an array or object, or a test local, which may hold its result.
    pub(super) reads_a_structure: bool,
}

/// Whether abbreviated oracle text reads the callee result as a structure
/// (`toContain`, `toMatchObject`, `deepEqual`, …) rather than primitive identity.
pub(super) fn oracle_text_reads_structure(text: &str) -> bool {
    [
        ").toStrictEqual(",
        ").toEqual(",
        ").toMatchObject(",
        ").toHaveProperty(",
        ").toHaveLength(",
        ").toContain(",
        ").toContainEqual(",
        ").toBeInstanceOf(",
        "assert.deepStrictEqual(",
        "assert.deepEqual(",
        "assert.partialDeepStrictEqual(",
        "t.assert.deepStrictEqual(",
        "t.assert.deepEqual(",
        "t.deepEqual(",
        "t.like(",
        ").to.deep.",
        ").to.eql(",
        ").to.eqls(",
        ").to.contain(",
        ").to.includes(",
        ").to.contains(",
        ").to.members(",
        ").to.lengthOf(",
        ").to.property(",
        ").to.include(",
    ]
    .iter()
    .any(|token| text.contains(token))
}

impl RelatedCheck<'_> {
    /// A structural equality check of one primitive literal (`toEqual(3)`).
    fn compares_a_primitive(self) -> bool {
        [
            ".toEqual(",
            ".toStrictEqual(",
            ".deepEqual(",
            ".deepStrictEqual(",
            ".eql(",
            ".eqls(",
            ".deep.equal(",
        ]
        .iter()
        .any(|check| self.text.contains(check))
            && self.expected.map(str::trim).is_some_and(|expected| {
                matches!(expected, "true" | "false" | "null" | "undefined")
                    || is_string_literal(expected)
                    || is_number_literal(expected)
            })
    }
}

/// Whether `shape`, before it is respelled, compares a value rather than
/// checking a throw.
pub(super) fn is_value_comparison(shape: &str) -> bool {
    matches!(matcher_parts(shape), Some((_, Matcher::ToBe, _)))
}

/// The check that `shape`'s call throws, for a call that throws where a value
/// comparison was planned (#21886). `argument` is what `toThrow` takes. `None`
/// unless `shape` compares the value of one call that `is_call` accepts.
pub(super) fn throw_check(
    shape: &str,
    style: AssertionStyle,
    argument: &str,
    is_call: impl Fn(&str) -> bool,
) -> Option<String> {
    let (value, Matcher::ToBe, _) = matcher_parts(shape)? else {
        return None;
    };
    let value = value.trim();
    if !is_call(value) {
        return None;
    }
    let thunk = throwing_function(value);
    Some(match style {
        AssertionStyle::Matcher => format!("expect({thunk}).toThrow({argument})"),
        // AVA compares the whole message, which `argument` is.
        AssertionStyle::Ava if is_string_literal(argument) => {
            format!("t.throws({thunk}, {{ message: {argument} }})")
        }
        _ => respell(&format!("expect({value}).toThrow({argument})"), style),
    })
}

/// The placeholder ripr writes where the reader fills in the expected value.
const EXPECTED_PLACEHOLDER: &str = "expected";

/// `value` as the function a `throws` assertion calls. A test that pins a
/// throw already passes one (`() => parse(-1)`); wrapping it again gives a
/// function that returns a function and never throws.
fn throwing_function(value: &str) -> String {
    if is_function_expression(value) {
        value.trim().to_string()
    } else {
        format!("() => {value}")
    }
}

/// Whether `text` is an arrow function (`() => f(x)`, `x => f(x)`, `async () =>
/// f(x)`) or a `function` expression, in parentheses or not.
fn is_function_expression(text: &str) -> bool {
    let mut text = text.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|inner| balanced(inner))
    {
        text = inner.trim();
    }
    let text = text
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        .map_or(text, str::trim_start);
    if text
        .strip_prefix("function")
        .is_some_and(|rest| !rest.starts_with(is_identifier_char))
    {
        return true;
    }
    // The parameters are one name or one parenthesized list. An arrow later in
    // the text belongs to a callback argument (`f(x => x)`).
    text.match_indices("=>").next().is_some_and(|(at, _)| {
        let parameters = text[..at].trim();
        (!parameters.is_empty() && parameters.chars().all(is_identifier_char))
            || (parameters.starts_with('(')
                && parameters.ends_with(')')
                && balanced(&parameters[1..parameters.len() - 1]))
    })
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The `node:assert` `throws` expectation for a `toThrow(argument)`.
///
/// A string second argument to `assert.throws` is the failure *message*, not
/// an error matcher, so `assert.throws(fn, 'boom')` passes for any thrown
/// error. A pinned message is wrapped as `{ message: 'boom' }`. A RegExp is
/// wrapped too: bare, it is matched against `Error: boom`, so an anchored
/// `/^boom$/` that passes in Jest would fail. A class and ripr's own
/// placeholder stay as written. Any other argument (`'a' + b`, a variable) may
/// be a string at run time, so it has no spelling here that is sure to keep
/// the check: `None`.
fn node_throws_matcher(argument: &str) -> Option<String> {
    if is_string_literal(argument) || is_regex_literal(argument) {
        Some(format!("{{ message: {argument} }}"))
    } else if argument == EXPECTED_PLACEHOLDER || is_error_constructor(argument) {
        Some(argument.to_string())
    } else {
        None
    }
}

/// The AVA `t.throws` expectation for a Jest `toThrow` argument, when the
/// argument is an error constructor name, a regex literal or ripr's own
/// placeholder.
fn ava_throw_expectation(argument: &str) -> Option<String> {
    if argument == EXPECTED_PLACEHOLDER {
        Some(argument.to_string())
    } else if is_error_constructor(argument) {
        Some(format!("{{ instanceOf: {argument} }}"))
    } else if is_regex_literal(argument) {
        Some(format!("{{ message: {argument} }}"))
    } else {
        None
    }
}

/// `TypeError` or `errors.ParseError`: identifier segments, the last one
/// capitalized as a constructor is. An all-capitals name (`EXPECTED_MESSAGE`)
/// is a constant, which may hold a string.
fn is_error_constructor(argument: &str) -> bool {
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    argument.split('.').all(identifier)
        && argument.rsplit('.').next().is_some_and(|last| {
            last.starts_with(|c: char| c.is_ascii_uppercase())
                && last.contains(|c: char| c.is_ascii_lowercase())
        })
}

/// `/re/` or `/re/flags`.
fn is_regex_literal(argument: &str) -> bool {
    argument.len() > 2
        && argument.starts_with('/')
        && argument.rfind('/').is_some_and(|end| {
            end > 0 && argument[end + 1..].chars().all(|c| c.is_ascii_alphabetic())
        })
}

/// Whether `text` is one number or `BigInt` literal: `-3`, `1_000`, `0x2`, `10n`.
fn is_number_literal(text: &str) -> bool {
    let text = text.trim_start_matches('-');
    text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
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
