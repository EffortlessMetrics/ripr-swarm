//! RIPR-SPEC-0243 rule 4: an error payload that passes on both versions of
//! the changed line is not an exact discriminator.
//!
//! The oracle extractor reads `toThrow("...")`, `toThrow(SomeError)`, chai
//! `to.throw("...")` and `node:assert` `throws` / `rejects` payloads as
//! `exact_error_variant` without seeing the change. This module reads the
//! changed line's old and new text and decides whether that payload can tell
//! the two versions apart; when it cannot, the classifier reads the
//! assertion as `broad_error` / weak.
//!
//! On a message-only change a payload credits when it matches exactly one
//! of the old and new messages. RIPR-SPEC-0243 words this as "excludes the
//! old message", which assumes the test passes on the new side; the corpus
//! (#6686) also scores tests that pin the old message and fail on the new
//! one, and those discriminate the change just as well.

use super::*;

pub(super) mod own_error_message;
mod payload_call;

pub(crate) use payload_call::{
    PayloadCallReach, payload_call_may_reach_owner, payload_call_reach_owner, payload_is_owner_call,
};

/// One lexical token of a changed line, as far as rule 4 needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LineToken {
    /// A string literal or an interpolation-free template literal, by value.
    Literal(String),
    /// A template literal with interpolations: its literal text pieces and
    /// the raw interpolation sources.
    Template {
        pieces: Vec<String>,
        interpolations: Vec<String>,
    },
    /// Any other run of non-space characters, or one punctuation character.
    Other(String),
}

/// Split `text` into [`LineToken`]s. Returns `None` for an unterminated
/// literal, so a line ripr cannot read never counts as message-only.
fn tokenize(text: &str) -> Option<Vec<LineToken>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // A trailing `// comment` is not code; an apostrophe in it must not
        // open a literal.
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '"' || ch == '\'' {
            let mut value = String::new();
            i += 1;
            loop {
                let c = *chars.get(i)?;
                i += 1;
                if c == ch {
                    break;
                }
                if c == '\\' {
                    value.push(unescape(*chars.get(i)?)?);
                    i += 1;
                } else {
                    value.push(c);
                }
            }
            tokens.push(LineToken::Literal(value));
            continue;
        }
        if ch == '`' {
            let mut pieces = vec![String::new()];
            let mut interpolations = Vec::new();
            i += 1;
            loop {
                let c = *chars.get(i)?;
                i += 1;
                if c == '`' {
                    break;
                }
                if c == '\\' {
                    let escaped = unescape(*chars.get(i)?)?;
                    i += 1;
                    if let Some(piece) = pieces.last_mut() {
                        piece.push(escaped);
                    }
                } else if c == '$' && chars.get(i) == Some(&'{') {
                    i += 1;
                    let mut depth = 1usize;
                    let mut raw = String::new();
                    loop {
                        let c = *chars.get(i)?;
                        i += 1;
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        raw.push(c);
                    }
                    interpolations.push(raw.split_whitespace().collect::<Vec<_>>().join(" "));
                    pieces.push(String::new());
                } else if let Some(piece) = pieces.last_mut() {
                    piece.push(c);
                }
            }
            if interpolations.is_empty() {
                tokens.push(LineToken::Literal(pieces.concat()));
            } else {
                tokens.push(LineToken::Template {
                    pieces,
                    interpolations,
                });
            }
            continue;
        }
        if crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.' {
            let start = i;
            while i < chars.len()
                && (crate::analysis::is_name_letter(chars[i])
                    || chars[i] == '_'
                    || chars[i] == '$'
                    || chars[i] == '.')
            {
                i += 1;
            }
            tokens.push(LineToken::Other(chars[start..i].iter().collect()));
            continue;
        }
        tokens.push(LineToken::Other(ch.to_string()));
        i += 1;
    }
    Some(tokens)
}

/// The value of a one-character escape (`\n` is a newline). `None` for
/// `\x`, `\u` and a line continuation, which ripr does not decode, so the
/// literal stays unreadable rather than misread.
fn unescape(escaped: char) -> Option<char> {
    match escaped {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'b' => Some('\u{8}'),
        'f' => Some('\u{c}'),
        'v' => Some('\u{b}'),
        '0' => Some('\0'),
        'x' | 'u' | '\n' | '\r' => None,
        other => Some(other),
    }
}

/// Whether a `throw ...` token run throws a primitive literal.
fn throws_primitive(throw: &[LineToken]) -> bool {
    matches!(throw, [LineToken::Other(keyword), operand, ..]
        if keyword == "throw"
            && (matches!(operand, LineToken::Literal(_) | LineToken::Template { .. })
                || matches!(operand, LineToken::Other(word)
                    if word.chars().next().is_some_and(|c| c.is_ascii_digit()))))
}

/// Whether a `throw ...` / `Promise.reject(...)` token run throws or
/// rejects a primitive: its operand opens with a literal or a number.
fn rejects_primitive(throw: &[LineToken]) -> bool {
    let operand = match throw.get(1) {
        Some(LineToken::Other(open)) if open == "(" => throw.get(2),
        other => other,
    };
    match operand {
        Some(LineToken::Literal(_) | LineToken::Template { .. }) => true,
        Some(LineToken::Other(word)) => word.chars().next().is_some_and(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// Whether a `throw ...` token run throws a built-in error class
/// (`new TypeError(...)` or `Error(...)`), which is an `Error`.
fn throws_builtin_error(throw: &[LineToken]) -> bool {
    let rest = match throw {
        [LineToken::Other(keyword), LineToken::Other(new), rest @ ..]
            if keyword == "throw" && new == "new" =>
        {
            rest
        }
        [LineToken::Other(keyword), rest @ ..] if keyword == "throw" => rest,
        _ => return false,
    };
    matches!(rest, [LineToken::Other(class), LineToken::Other(open), ..]
        if open == "(" && BUILTIN_ERROR_CLASSES.contains(&class.as_str()))
}

/// Whether the owner body calls something that may throw or reject with a
/// message of its own: any member call, or a call to a name that is neither
/// an owner parameter, a keyword, nor a `new` construction. Conservative.
fn calls_unknown_function(masked: &str, params: &[String]) -> bool {
    calls_unknown_function_except(masked, params, false)
}

/// `Math` methods that return a number (or `NaN`) and throw only while
/// coercing an argument: a BigInt, a throwing `valueOf`, or a spread
/// iterator. Such an error does not carry the owner's literal message, so a
/// test pinning that message still fails on it rather than passing.
const PURE_MATH_METHODS: &[&str] = &[
    "abs", "ceil", "floor", "max", "min", "round", "sign", "sqrt", "trunc",
];

/// Whether the invocation whose argument list opens at `open_paren` in
/// `body_chars` may throw or reject with a message of its own
/// (#18995). Optional [`pure_math`] treats pure `Math` methods as known
/// non-message throwers.
pub(super) fn masked_invocation_may_throw(
    body: &str,
    body_chars: &[char],
    open_paren: usize,
    params: &[String],
    pure_math: bool,
) -> bool {
    const KEYWORDS: [&str; 9] = [
        "if", "for", "while", "switch", "catch", "function", "return", "typeof", "await",
    ];
    let mut end = open_paren;
    while end > 0 && body_chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0
        && (crate::analysis::is_name_letter(body_chars[start - 1])
            || matches!(body_chars[start - 1], '_' | '$' | '.'))
    {
        start -= 1;
    }
    let word: String = body_chars[start..end].iter().collect();
    if word.is_empty() {
        // `) (` or an arrow / grouping paren: a call on a value is unknown
        // only when it follows `)` or `]`.
        if matches!(body_chars.get(end.wrapping_sub(1)), Some(')' | ']')) {
            return true;
        }
        // A generic call `fn<T>(...)`: `>` flush against the paren, not
        // an arrow (`=>`, `->`), with a `<` before it.
        if end == open_paren
            && end >= 2
            && body_chars[end - 1] == '>'
            && !matches!(body_chars[end - 2], '=' | '-')
            && body_chars[..end - 1].contains(&'<')
        {
            return true;
        }
        return false;
    }
    if pure_math
        && word
            .strip_prefix("Math.")
            .is_some_and(|method| PURE_MATH_METHODS.contains(&method))
    {
        return false;
    }
    if word.contains('.') {
        return true;
    }
    let constructed = word_before_is(body_chars, start, "new");
    if KEYWORDS.contains(&word.as_str()) {
        return false;
    }
    // `new Error(..)` and other built-in constructions run no user code;
    // `new Custom(..)` can throw from its constructor.
    if constructed && NON_THROWING_BUILTINS.contains(&word.as_str()) {
        return false;
    }
    if constructed && BUILTIN_ERROR_CLASSES.contains(&word.as_str()) {
        return false;
    }
    // A parameter callback may throw its own error. It is exempt only
    // inside a `try` block of a body that has a `catch`, where what it
    // throws is caught and cannot be the owner's thrown value.
    if params.contains(&word) && body.contains("catch") && inside_try_block(body_chars, open_paren)
    {
        return false;
    }
    true
}

/// [`calls_unknown_function`], optionally treating a pure `Math` method call
/// (`Math.floor(a / b)`) as known: it throws no message of its own.
fn calls_unknown_function_except(masked: &str, params: &[String], pure_math: bool) -> bool {
    // The signature is not a call; scan from the body's first `{`.
    let body = masked.find('{').map_or(masked, |at| &masked[at..]);
    let chars: Vec<char> = body.chars().collect();
    for (at, ch) in chars.iter().enumerate() {
        if *ch != '(' {
            continue;
        }
        if masked_invocation_may_throw(body, &chars, at, params, pure_math) {
            return true;
        }
    }
    false
}

/// Whether a removed line could have thrown or rejected the old side's
/// error (#13827): it names `throw`, `reject`, `Promise`, `new`, `await` or
/// `yield` anywhere in its raw text, holds a template, opens with `(`, or
/// calls anything but a pure `Math` method. Conservative: a removed
/// signature or any call counts, so the message pin is refused rather than
/// guessed. A throwing setter or coercion hook is not read.
pub(crate) fn removed_line_may_throw(line: &str) -> bool {
    let names = |word: &str| {
        line.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .any(|token| token == word)
    };
    if ["throw", "reject", "Promise", "new", "await", "yield"]
        .iter()
        .any(|word| names(word))
    {
        return true;
    }
    let masked = ts_mask_literals_and_comments(line);
    // A template (possibly tagged, or spanning lines) or a line that opens
    // with `(` (a call whose callee sits on the line above) is unread.
    if line.contains('`') || masked.trim_start().starts_with('(') {
        return true;
    }
    // Scan the whole line: the leading `{` stops the signature skip.
    calls_unknown_function_except(&format!("{{{masked}"), &[], true)
}

/// Whether the text before `at`, trailing whitespace aside, ends with `word`.
/// Reads back from `at` only as far as `word` reaches, because it is asked
/// for every call in an owner.
fn word_before_is(chars: &[char], at: usize, word: &str) -> bool {
    let mut before = chars[..at].iter().rev().skip_while(|ch| ch.is_whitespace());
    word.chars()
        .rev()
        .all(|expected| before.next() == Some(&expected))
}

/// Built-in error classes of which none inherits from another.
pub(super) const SIBLING_CLASSES: [&str; 6] = [
    "TypeError",
    "RangeError",
    "SyntaxError",
    "EvalError",
    "URIError",
    "ReferenceError",
];

const NON_THROWING_BUILTINS: &[&str] = &[
    "Map", "Set", "WeakMap", "WeakSet", "Date", "Array", "Object", "RegExp",
];

/// Whether position `at` of the masked `chars` sits inside a `try { ... }`
/// block (the catch and finally blocks are not part of it).
fn inside_try_block(chars: &[char], at: usize) -> bool {
    let mut stack: Vec<bool> = Vec::new();
    for (index, ch) in chars[..at].iter().enumerate() {
        match ch {
            '{' => {
                let is_try = word_before_is(chars, index, "try")
                    && !chars[..index]
                        .iter()
                        .rev()
                        .skip_while(|c| c.is_whitespace())
                        .nth(3)
                        .is_some_and(|c| {
                            crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
                        });
                stack.push(is_try);
            }
            '}' => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack.contains(&true)
}

/// The built-in class a `throw new X(...)` / `throw X(...)` run constructs.
fn builtin_class(throw: &[LineToken]) -> Option<String> {
    let rest = match throw {
        [LineToken::Other(keyword), LineToken::Other(new), rest @ ..]
            if keyword == "throw" && new == "new" =>
        {
            rest
        }
        [LineToken::Other(keyword), rest @ ..] if keyword == "throw" => rest,
        _ => return None,
    };
    match rest {
        [LineToken::Other(class), LineToken::Other(open), ..]
            if open == "(" && BUILTIN_ERROR_CLASSES.contains(&class.as_str()) =>
        {
            Some(class.clone())
        }
        _ => None,
    }
}

/// Whether two `throw ...` runs construct different built-in error classes
/// and are otherwise token for token the same. A built-in error's message
/// is its first argument as a string, so equal arguments give equal
/// messages; a user class may build its own message and is not read.
fn builtin_class_alone_differs(old: &[LineToken], new: &[LineToken]) -> bool {
    let (Some(old_class), Some(new_class)) = (builtin_class(old), builtin_class(new)) else {
        return false;
    };
    if old_class == new_class || old.len() != new.len() {
        return false;
    }
    let mut class_seen = false;
    for (before, after) in old.iter().zip(new) {
        if before == after {
            continue;
        }
        let is_class_pair = matches!((before, after), (LineToken::Other(a), LineToken::Other(b))
            if *a == old_class && *b == new_class);
        if class_seen || !is_class_pair {
            return false;
        }
        class_seen = true;
    }
    class_seen
}

/// Whether a `throw ...` token run rethrows one plain local (`throw err;`).
fn throws_forwarded_local(throw: &[LineToken]) -> bool {
    matches!(without_trailing_semicolon(throw), [LineToken::Other(keyword), LineToken::Other(name)]
        if keyword == "throw"
            && name != "new"
            && name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
            && name.chars().all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
}

/// Drop a statement-ending `;`, which adds no behavior.
fn without_trailing_semicolon(tokens: &[LineToken]) -> &[LineToken] {
    match tokens.split_last() {
        Some((LineToken::Other(last), rest)) if last == ";" => rest,
        _ => tokens,
    }
}

/// Whether `token` is a `throw` keyword or a `Promise.reject` callee.
fn is_throw_site(token: &LineToken) -> bool {
    matches!(token, LineToken::Other(word) if word == "throw" || word == "Promise.reject")
}

/// How many `throw` / `Promise.reject` sites the line has. More than one
/// makes the first-site message untrustworthy (#7950). Template
/// interpolations are scanned too: a second site inside `` `${throw ...}` ``
/// is still a site on the line. An interpolation that cannot be tokenized
/// counts as one unread site so the first-site message is not trusted.
fn throw_site_count(tokens: &[LineToken]) -> usize {
    tokens.iter().map(throw_sites_in_token).sum()
}

fn throw_sites_in_token(token: &LineToken) -> usize {
    if is_throw_site(token) {
        return 1;
    }
    match token {
        LineToken::Template { interpolations, .. } => interpolations
            .iter()
            .map(|source| match tokenize(source) {
                Some(nested) => throw_site_count(&nested),
                None => 1,
            })
            .sum(),
        _ => 0,
    }
}

/// The tokens before and from the `throw` keyword or the `Promise.reject`
/// callee, or `None` when the line has neither.
fn split_at_throw(tokens: &[LineToken]) -> Option<(&[LineToken], &[LineToken])> {
    let index = tokens.iter().position(is_throw_site)?;
    Some(tokens.split_at(index))
}

/// A direct throw's runtime constructor and whether it takes just a string
/// literal. Parentheses and TypeScript type arguments do not name a new
/// class. A call without `new` can be a factory, so it gives no message.
fn thrown_constructor<'s>(file: &Path, line: &'s str) -> Option<(&'s str, bool)> {
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, line, source_type_for(file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        // A changed line can end at `throw new Q(`. Its class can
        // rule out an edit, but a fragment never proves a message.
        let raised = line.trim().strip_prefix("throw ")?.trim_start();
        let (name, _) = raised.strip_prefix("new ")?.split_once(['(', '<'])?;
        return Some((name.trim(), false));
    }
    let [Statement::ThrowStatement(raised)] = parsed.program.body.as_slice() else {
        return None;
    };
    let (callee, literal) = match raised.argument.get_inner_expression() {
        Expression::NewExpression(new) => (
            &new.callee,
            matches!(new.arguments.as_slice(), [Argument::StringLiteral(_)]),
        ),
        Expression::CallExpression(call) => (&call.callee, false),
        _ => return None,
    };
    Some((
        callee.get_inner_expression().span().source_text(line),
        literal,
    ))
}

/// The text of a literal operand, `None` for anything else.
fn literal_value(token: &LineToken) -> Option<&str> {
    match token {
        LineToken::Literal(value) => Some(value),
        _ => None,
    }
}

/// The facts rule 4 reads from one changed line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ErrorChangeFacts {
    /// Functions around the changed line that the owner only hands out. An
    /// error in one is seen only by a test that names it (#22675).
    pub(crate) handed_out: Vec<String>,
    /// Every token that differs between the old and new line lies inside the
    /// message argument of the thrown or rejected error (or the thrown
    /// operand itself), and the argument changed: a literal's value, or a
    /// whole operand such as `+ max` (amended 2026-10-14). A respelling that
    /// reads the same message on both sides is not message-only.
    pub(crate) message_only: bool,
    /// The old thrown message with adjacent `+` literals joined; `None` when
    /// an operand is not a literal or the message cannot be located.
    pub(crate) old_message: Option<String>,
    /// The new thrown message, read the same way.
    pub(crate) new_message: Option<String>,
    /// Both sides construct the same class of the project, which was read and
    /// gives them the same message (#23134).
    own_message_kept: bool,
    /// Both sides construct a class of the project whose chain was followed
    /// to a built-in error.
    own_error_read: bool,
    /// Both sides throw under the same guard, one a primitive literal and
    /// the other a built-in error (`throw "bad"` to `throw new Error("bad")`,
    /// or back): a bare `Error` class check passes on one side only.
    pub(crate) primitive_throw_flips: bool,
    /// `String(err)` of the old thrown value when ripr knows it: the message
    /// of a thrown primitive, or `Name: message` for a built-in error class
    /// (`Error: blank`). A user class may set any `name`, so it stays `None`.
    pub(crate) old_string_form: Option<String>,
    /// The new side's `String(err)`, read the same way.
    pub(crate) new_string_form: Option<String>,
    /// The old side throws or rejects a primitive (`throw "bad"`,
    /// `Promise.reject("bad")`), so the rejected reason is the message
    /// itself rather than an `Error` carrying it.
    pub(crate) old_primitive: bool,
    /// The new side's [`Self::old_primitive`].
    pub(crate) new_primitive: bool,
    /// The old side rethrows a local (`throw lastError;`), so its message is
    /// whatever that local held and ripr cannot read it.
    pub(crate) old_forwarded: bool,
    /// The changed line is the only `throw` / `reject` site of the owner
    /// (set by the caller from the owner source; `false` when unread).
    pub(crate) sole_throw_site: bool,
    /// The built-in error class each side constructs (`new RangeError(..)`),
    /// `None` for any other thrown value or class.
    pub(crate) old_builtin_class: Option<String>,
    /// The new side's [`Self::old_builtin_class`].
    pub(crate) new_builtin_class: Option<String>,
    /// The two sides construct different built-in error classes and every
    /// other token of the line is the same (`new RangeError("bad")` to
    /// `new TypeError("bad")`), so both versions carry the same message for
    /// the same call and only the class tells them apart (#17989).
    pub(crate) builtin_class_only: bool,
    /// The old message as text around interpolation holes, kept only when a
    /// hole exists and both sides interpolate the same expressions, so the
    /// same call fills both versions alike.
    old_shape: Option<MessageShape>,
    /// The new side's [`Self::old_shape`].
    new_shape: Option<MessageShape>,
    /// An old line was read for this change (`false` for a pure addition).
    old_line_read: bool,
    /// [`Self::sole_throw_site`], with pure `Math` method calls in the owner
    /// treated as unable to throw (#13827).
    sole_throw_site_allowing_pure_math: bool,
    /// The old line calls something that may throw its own error: any call
    /// but a pure `Math` method or a built-in construction (#13827).
    old_line_calls_unknown: bool,
    /// The owner's other `throw` statements and `reject` calls, read from the
    /// owner source after the change; `None` when the owner is unread
    /// (#18868).
    other_throw_sites: Option<Vec<String>>,
    /// Both sides throw and the text before the throw site is the same, so
    /// the change lies inside the thrown expression (#17576).
    throw_prefix_unchanged: bool,
    /// The properties of the thrown error the edit can move; `None` when
    /// ripr does not follow them (#20319).
    moved_error_keys: Option<match_object_keys::MovedErrorKeys>,
    /// The owner was read and catches nothing, so an error it throws keeps
    /// its message (#22811).
    catches_nothing: bool,
}

impl ErrorChangeFacts {
    /// Read the facts for a changed line. With no old line (a pure
    /// addition, or a preview that reads only the current bytes) the old
    /// side stays unread, so `message_only` and `separates` remain
    /// unestablished while the new side's thrown message is still known.
    pub(crate) fn read(old_line: Option<&str>, new_line: &str) -> Self {
        let old_tokens = old_line.and_then(tokenize);
        let old_split = old_tokens.as_deref().and_then(split_at_throw);
        // Two sites on one line: the first-site message is not the thrown
        // value of every path, so it is unread. The split itself stays,
        // because refusing it would leave `message_only` false and restore
        // the ladder's credit (#7950, RIPR-SPEC-0243 rule 4).
        let old_ambiguous = old_tokens
            .as_deref()
            .is_some_and(|tokens| throw_site_count(tokens) > 1);
        let (old_message, old_string_form) = if old_ambiguous {
            (None, None)
        } else {
            (
                old_split.and_then(|(_, throw)| thrown_message(throw)),
                old_split.and_then(|(_, throw)| thrown_string_form(throw)),
            )
        };
        let new_tokens = tokenize(new_line);
        let new_split = new_tokens.as_deref().and_then(split_at_throw);
        let new_ambiguous = new_tokens
            .as_deref()
            .is_some_and(|tokens| throw_site_count(tokens) > 1);
        let (new_message, new_string_form) = if new_ambiguous {
            (None, None)
        } else {
            (
                new_split.and_then(|(_, throw)| thrown_message(throw)),
                new_split.and_then(|(_, throw)| thrown_string_form(throw)),
            )
        };
        let (old_shape, new_shape) = if old_ambiguous || new_ambiguous {
            (None, None)
        } else {
            let shape = |split: Option<(&[LineToken], &[LineToken])>| {
                split
                    .and_then(|(_, throw)| thrown_message_shape(throw))
                    .filter(|shape| !shape.holes.is_empty())
            };
            match (shape(old_split), shape(new_split)) {
                (Some(old), Some(new)) if old.holes == new.holes => (Some(old), Some(new)),
                _ => (None, None),
            }
        };
        let message_only = match (old_split, new_split) {
            (Some((old_prefix, old_throw)), Some((new_prefix, new_throw))) => {
                let (old_throw, new_throw) = (
                    without_trailing_semicolon(old_throw),
                    without_trailing_semicolon(new_throw),
                );
                // The same-message exception stays on the argument path:
                // on the literal path a changed later argument (`cause:
                // "x"` against `cause: "y"`) reads the same first-argument
                // message, and lifting `message_only` there would leave
                // the ladder's credit on a test that passes on both sides.
                old_prefix == new_prefix
                    && (literals_alone_differ(old_throw, new_throw)
                        || (message_argument_alone_differs(old_throw, new_throw)
                            && !same_readable_message(
                                old_message.as_deref(),
                                new_message.as_deref(),
                            )))
            }
            _ => false,
        };
        let primitive_throw_flips = match (old_split, new_split) {
            (Some((old_prefix, old_throw)), Some((new_prefix, new_throw))) => {
                // A later site can throw an Error on both versions, so a
                // first-site primitive/Error flip must not credit
                // `toThrow(Error)` (#7950).
                !old_ambiguous
                    && !new_ambiguous
                    && old_prefix == new_prefix
                    && ((throws_primitive(old_throw) && throws_builtin_error(new_throw))
                        || (throws_builtin_error(old_throw) && throws_primitive(new_throw)))
            }
            _ => false,
        };
        let builtin_class_only = !old_ambiguous
            && !new_ambiguous
            && match (old_split, new_split) {
                (Some((old_prefix, old_throw)), Some((new_prefix, new_throw))) => {
                    old_prefix == new_prefix && builtin_class_alone_differs(old_throw, new_throw)
                }
                _ => false,
            };
        Self {
            handed_out: Vec::new(),
            message_only,
            builtin_class_only,
            old_message,
            new_message,
            own_message_kept: false,
            own_error_read: false,
            primitive_throw_flips,
            old_string_form,
            new_string_form,
            old_primitive: old_split.is_some_and(|(_, throw)| rejects_primitive(throw)),
            new_primitive: new_split.is_some_and(|(_, throw)| rejects_primitive(throw)),
            old_forwarded: old_split.is_some_and(|(_, throw)| throws_forwarded_local(throw)),
            sole_throw_site: false,
            old_builtin_class: old_split
                .filter(|_| !old_ambiguous)
                .and_then(|(_, throw)| builtin_class(throw)),
            new_builtin_class: new_split
                .filter(|_| !new_ambiguous)
                .and_then(|(_, throw)| builtin_class(throw)),
            old_shape,
            new_shape,
            old_line_read: old_line.is_some(),
            sole_throw_site_allowing_pure_math: false,
            throw_prefix_unchanged: matches!(
                (old_split, new_split),
                (Some((old_prefix, _)), Some((new_prefix, _))) if old_prefix == new_prefix
            ),
            old_line_calls_unknown: old_line.is_some_and(|line| {
                let masked = ts_mask_literals_and_comments(line);
                calls_unknown_function_except(&format!("{{{masked}"), &[], true)
            }),
            other_throw_sites: None,
            moved_error_keys: None,
            catches_nothing: false,
        }
    }

    /// The literal message a `toThrow('<message>')` repair may pin for this
    /// change (#13827), or `None`. Only for a generic `Error` whose new
    /// message is a plain literal at the owner's sole throw site (pure `Math`
    /// calls allowed), and only
    /// when the old side cannot also satisfy that substring check: either
    /// the line is a pure addition, or the old side threw a known message
    /// that does not contain the new one. A shortened message
    /// (`'division by zero occurred'` to `'division by zero'`), an unread
    /// old message, or a replaced non-throw line stays `None`, since pinning
    /// would pass on both versions or is not established to discriminate.
    pub(crate) fn pinnable_generic_error_message(&self) -> Option<&str> {
        if !self.sole_throw_site_allowing_pure_math
            || self.new_builtin_class.as_deref() != Some("Error")
        {
            return None;
        }
        let message = self.new_message.as_deref().filter(|m| !m.is_empty())?;
        if self.new_shape.is_some() {
            return None;
        }
        if self.old_line_read {
            // The old message is the runtime message only for a built-in
            // error class: a user class or factory (`new NotFoundError('user')`
            // with `super(`${r} not found`)`) can build a longer one, and a
            // call inside the old line can throw first.
            if self.old_builtin_class.is_none() || self.old_line_calls_unknown {
                return None;
            }
            let old = self.old_message.as_deref()?;
            if old.contains(message) {
                return None;
            }
        }
        Some(message)
    }

    /// When a bare class check would also accept the previous throw, return
    /// that class and the optional literal message that distinguishes it
    /// (#22005). Only a direct call with one replaced line supplies source
    /// for the message proof. An unknown constructor can change the message.
    pub(super) fn class_accepting_old_throw<'a>(
        &'a self,
        owner: &TypeScriptOwner,
        index: &ReExportIndex,
        lines: (&str, &str),
        discriminator: &'a str,
        message_source: Option<&str>,
    ) -> Option<(&'a str, Option<&'a str>)> {
        let class = discriminator
            .strip_prefix("throws ")?
            .split_whitespace()
            .next()?;
        if class == "Error" || !class.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        let (old, old_literal) = thrown_constructor(&owner.file, lines.0)?;
        // A class matcher uses instanceof. Walk only named, same-file bases.
        // A nonempty or opaque declaration rules out assuming the constructor
        // passes a literal through, even when the class itself would match.
        let mut seen = std::collections::HashSet::new();
        let mut root = old;
        let mut plain = true;
        while seen.insert(root) {
            let Some(fact) = index.local_class_heritage(&owner.file, root) else {
                break;
            };
            plain &= !fact.opaque && fact.empty_body;
            root = &fact.base;
        }
        if !seen.contains(class) {
            return None;
        }
        let message = message_source.and_then(|source| {
            if !plain
                || !BUILTIN_ERROR_CLASSES.contains(&root)
                || self.other_throw_sites.as_deref() != Some(&[])
            {
                return None;
            }
            let before = self.old_message.as_deref()?;
            let after = self.new_message.as_deref()?;
            if !old_literal
                || before.contains(after)
                || thrown_constructor(&owner.file, lines.1)? != (class, true)
            {
                return None;
            }
            let body = owner.source_text.as_deref()?;
            // Ignore only the constructor on this line. The projection
            // separately requires one literal as the whole new argument.
            let rest = ts_mask_literals_and_comments(&body.replacen(lines.1.trim(), "", 1));
            if calls_unknown_function_except(&rest, &owner.params, true)
                || rest
                    .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                    .any(|word| matches!(word, "catch" | "finally" | "await" | "throw" | "reject"))
                || super::throw_reach::binds_any(&owner.file, source, &[root])?
                || super::throw_reach::binds_any(&owner.file, body, &[class, old])?
            {
                return None;
            }
            Some(after)
        });
        Some((class, message))
    }

    /// The old and the new class, when the change swaps one built-in error
    /// class for a sibling of it and nothing else (#22006): naming the new one
    /// tells the two sides apart.
    pub(crate) fn swapped_builtin_class(&self) -> Option<(&str, &str)> {
        self.old_builtin_class
            .as_deref()
            .zip(self.new_builtin_class.as_deref())
            .filter(|(_, new)| self.builtin_class_only && self.builtin_sibling_swap_pinned(new))
    }

    /// The two sides construct different built-in sibling error classes
    /// (neither inherits from the other), and `pinned` names one of them. A
    /// chai class check uses `instanceof`, so only such a swap is certain to
    /// pass on one side and fail on the other; a user class, an alias or a
    /// subclass is not.
    fn builtin_sibling_swap_pinned(&self, pinned: &str) -> bool {
        match (
            self.old_builtin_class.as_deref(),
            self.new_builtin_class.as_deref(),
        ) {
            (Some(old), Some(new)) => {
                old != new
                    && SIBLING_CLASSES.contains(&old)
                    && SIBLING_CLASSES.contains(&new)
                    && (pinned == old || pinned == new)
            }
            _ => false,
        }
    }

    /// On a class-only change, whether an anchored regex source spells the
    /// old or the new class name right after its `^`. `String(err)` starts
    /// with the class name, so such a regex matches one version at most. A
    /// source with a `|` anywhere is refused: another branch may match the
    /// other class.
    fn regex_names_changed_class(&self, regex: &str) -> bool {
        let Some(rest) = regex.trim().strip_prefix("/^") else {
            return false;
        };
        // An alternation can match the other class through a later branch
        // (`/^TypeError:|^RangeError:/`), so the leading name proves nothing.
        if rest.contains('|') {
            return false;
        }
        [&self.old_builtin_class, &self.new_builtin_class]
            .into_iter()
            .flatten()
            .any(|class| {
                rest.strip_prefix(class.as_str())
                    .is_some_and(|tail| tail.starts_with(':'))
            })
    }

    /// Read both messages through the project's own error class (#23134).
    /// Changes nothing when the class cannot be followed.
    pub(crate) fn with_own_error_class(
        mut self,
        file: &Path,
        old_line: Option<&str>,
        new_line: &str,
        workspace_root: Option<&Path>,
    ) -> Self {
        if let (true, Some(old_line), Some(root)) = (self.message_only, old_line, workspace_root)
            && let Some((old, new)) = own_error_messages(root, file, old_line, new_line)
        {
            self.own_message_kept = old == new;
            self.own_error_read = true;
            self.old_message = Some(old);
            self.new_message = Some(new);
        }
        self
    }

    /// Record whether the changed line is the owner's only throw site, read
    /// from the owner's source after the change. `reject` and `new Promise` are
    /// refused too: any other way to reject could produce the pinned error.
    pub(crate) fn with_owner_source(
        mut self,
        owner_source: Option<&str>,
        owner_params: &[String],
        changed_line: &str,
        changed_file_line: Option<usize>,
        owner_source_start_line: Option<usize>,
    ) -> Self {
        let mut pure_math_sole = false;
        self.sole_throw_site = owner_source.is_some_and(|source| {
            let masked = super::classifier::ts_mask_keeping_byte_offsets(source);
            // The one throw site must be the changed line itself: another
            // sole throw elsewhere says nothing about the pinned change.
            let changed_is_the_throw = masked.len() == source.len()
                && masked
                    .lines()
                    .zip(source.lines())
                    .find(|(masked_line, _)| {
                        masked_line
                            .split(|c: char| {
                                !(crate::analysis::is_name_letter(c) || c == '_' || c == '$')
                            })
                            .any(|word| word == "throw")
                    })
                    .is_some_and(|(_, line)| line.trim() == changed_line.trim());
            if !changed_is_the_throw {
                return false;
            }
            let count = |word: &str| {
                masked
                    .match_indices(word)
                    .filter(|(at, _)| {
                        let before = masked[..*at].chars().next_back();
                        let after = masked[at + word.len()..].chars().next();
                        !before.is_some_and(|c| {
                            crate::analysis::is_name_letter(c) || c == '_' || c == '$'
                        }) && !after.is_some_and(|c| {
                            crate::analysis::is_name_letter(c) || c == '_' || c == '$'
                        })
                    })
                    .count()
            };
            let one_throw = count("throw") == 1
                && count("reject") == 0
                && !masked
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .contains("new Promise");
            pure_math_sole =
                one_throw && !calls_unknown_function_except(&masked, owner_params, true);
            one_throw && !calls_unknown_function(&masked, owner_params)
        });
        self.sole_throw_site_allowing_pure_math = pure_math_sole;
        self.catches_nothing = owner_source.is_some_and(|source| {
            !ts_mask_literals_and_comments(source)
                .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
                .any(|word| matches!(word, "catch" | "finally"))
        });
        self.other_throw_sites = owner_source.and_then(|source| {
            other_throw_sites::other_throw_sites(
                source,
                owner_params,
                changed_line,
                changed_file_line,
                owner_source_start_line,
            )
        });
        self
    }

    /// Reads which properties of the thrown error the edit can move, from
    /// the owner's file after the change (#20319). Only a one-for-one line
    /// replacement whose text before the throw is unchanged is read.
    pub(crate) fn with_moved_error_keys(
        mut self,
        file: &Path,
        line: usize,
        old_line: Option<&str>,
        new_line: &str,
        read_source: impl FnOnce() -> Option<String>,
    ) -> Self {
        if self.throw_prefix_unchanged
            && let Some(old_line) = old_line
            && let Some(source) = read_source()
        {
            self.moved_error_keys =
                match_object_keys::moved_error_keys(file, &source, line, old_line, new_line);
        }
        self
    }

    /// Whether an object payload is read by the properties the edit moves.
    pub(crate) fn reads_moved_error_keys(&self) -> bool {
        self.moved_error_keys.is_some()
    }

    /// Whether another throw or reject site of the owner may throw
    /// `message` (#18868): a test that pins it can then pass on both
    /// versions by reaching that site instead of the changed one. An unread
    /// owner may.
    fn another_site_may_throw(&self, message: &str) -> bool {
        self.other_throw_sites.as_ref().is_none_or(|sites| {
            sites
                .iter()
                .any(|site| other_throw_sites::site_may_carry(site, message))
        })
    }

    /// On a message-only change, whether a payload that `matches` a message
    /// tells the two versions apart: it matches exactly one of the old and
    /// new messages. A payload matching both passes on both versions; one
    /// matching neither, or an unreadable message, is not established.
    fn separates(&self, matches: impl Fn(&str) -> bool) -> bool {
        match (self.old_message.as_deref(), self.new_message.as_deref()) {
            (Some(old), Some(new)) => matches(old) != matches(new),
            _ => false,
        }
    }

    /// Whether the change only adds a throw of a known text that `matches`
    /// refuses (#22811). A check that passes with the new line then saw an
    /// error of another site. A user class can change the text it is given, so
    /// only a built-in error or a thrown literal is read.
    fn adds_throw_of_other_message(&self, matches: impl Fn(&str) -> bool) -> bool {
        !self.old_line_read
            && self.catches_nothing
            && self.new_string_form.is_some()
            && self
                .new_message
                .as_deref()
                .is_some_and(|text| !matches(text))
    }

    /// [`Self::separates`] for a message with interpolation holes: `text`
    /// can be the whole message of exactly one version whatever the holes
    /// hold, and the same call fills the holes of both. The other version's
    /// pieces cannot produce `text` for any fill, so the pinned message
    /// fails there.
    fn separates_shape(&self, text: &str) -> bool {
        match (&self.old_shape, &self.new_shape) {
            (Some(old), Some(new)) => old.can_equal(text) != new.can_equal(text),
            _ => false,
        }
    }

    /// [`Self::separates`] over `String(err)` instead of the message.
    fn separates_string_form(&self, matches: impl Fn(&str) -> bool) -> bool {
        match (
            self.old_string_form.as_deref(),
            self.new_string_form.as_deref(),
        ) {
            (Some(old), Some(new)) => matches(old) != matches(new),
            _ => false,
        }
    }
}

/// Whether a literal rejection equality's pinned reason still pins this
/// changed line's thrown message (#7315). The promoted
/// `expect(...).rejects.<equality>(<literal>)` assertion carries its pinned
/// reason in `expected_value_or_variant` while `error_payload` stays
/// `None`, so the rule-4 payload guard cannot read it. On a message-only
/// change the pinned reason must separate the two versions exactly as a
/// thrown-literal payload does; without a readable old side it must match
/// the changed line's own thrown message, because a reason this line never
/// produces observes a different throw site, not this change. The matcher
/// is an equality (`toBe`, `toEqual`, `toStrictEqual`), so the reason must
/// equal a message: a substring of one passes on neither version.
///
/// An equality against a string can only pass for a primitive reason: a
/// rejected `Error` never equals the string, whatever its message, so a
/// side that throws an `Error` gives no credit (#7944).
pub(crate) fn literal_rejection_credits(pinned: Option<&str>, facts: &ErrorChangeFacts) -> bool {
    let Some(value) = pinned.and_then(string_literal_value) else {
        return false;
    };
    if facts.message_only {
        return facts.old_primitive
            && facts.new_primitive
            && facts.separates(|message| message == value);
    }
    facts.new_primitive && facts.new_message.as_deref() == Some(value.as_str())
}

/// Whether the two thrown expressions differ only in literal values, and in
/// at least one of them. A literal respelled with the same value (other
/// quotes, a template without interpolation) is not a difference.
fn literals_alone_differ(old: &[LineToken], new: &[LineToken]) -> bool {
    if old.len() != new.len() {
        return false;
    }
    let mut changed = false;
    for (before, after) in old.iter().zip(new) {
        match (before, after) {
            (LineToken::Other(a), LineToken::Other(b)) if a == b => {}
            (LineToken::Literal(a), LineToken::Literal(b)) => changed |= a != b,
            (
                LineToken::Template {
                    pieces: a,
                    interpolations: ia,
                },
                LineToken::Template {
                    pieces: b,
                    interpolations: ib,
                },
            ) if ia == ib => changed |= a != b,
            _ => return false,
        }
    }
    changed
}

/// The tokens before the message argument of a `throw ...` /
/// `Promise.reject(...)` run, the argument itself, and the tokens after it,
/// split where [`thrown_message`] reads the message.
///
/// The argument is the first argument of a call or construction whose
/// callee is a name or a dotted path, optionally with type arguments
/// (`new RangeError(...)`, `errors.make(...)`, `make<T>(...)`); the callee
/// stays in the head, so a changed class or factory is not message-only.
/// Any other operand (a ternary, a sequence, an unclosed line) is read
/// whole. The split falls back rather than refusing, because a refusal
/// leaves `message_only` false and the ladder's credit in place: a shape it
/// cannot read may only remove credit (RIPR-SPEC-0243 rule 4).
fn split_message_argument(throw: &[LineToken]) -> Option<(usize, usize)> {
    let mut start = 1;
    if let Some(LineToken::Other(word)) = throw.get(start)
        && word == "("
    {
        start += 1;
    }
    if matches!(throw.get(start), Some(LineToken::Other(word)) if word == "new") {
        start += 1;
    }
    let called = match call_argument_start(throw, start) {
        Some(argument) => {
            start = argument;
            true
        }
        None => false,
    };
    let mut depth = 0usize;
    let mut end = start;
    while let Some(token) = throw.get(end) {
        match token {
            LineToken::Other(open) if open == "(" || open == "[" || open == "{" => depth += 1,
            LineToken::Other(close) if close == ")" || close == "]" || close == "}" => {
                let Some(next) = depth.checked_sub(1) else {
                    break;
                };
                depth = next;
            }
            // In a call, a top-level comma ends the first argument; in a
            // whole operand it is the sequence operator and stays inside.
            LineToken::Other(comma) if comma == "," && depth == 0 && called => break,
            _ => {}
        }
        end += 1;
    }
    (end > start).then_some((start, end))
}

/// The index just past the `(` of a call at `at` whose callee is one name
/// or dotted path (the tokenizer keeps `errors.make` as one word), with an
/// optional balanced `<...>` type-argument list.
fn call_argument_start(throw: &[LineToken], at: usize) -> Option<usize> {
    let Some(LineToken::Other(callee)) = throw.get(at) else {
        return None;
    };
    if !callee
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
    {
        return None;
    }
    let mut next = at + 1;
    if matches!(throw.get(next), Some(LineToken::Other(open)) if open == "<") {
        let mut depth = 0usize;
        loop {
            match throw.get(next)? {
                LineToken::Other(open) if open == "<" => depth += 1,
                LineToken::Other(close) if close == ">" => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        next += 1;
                        break;
                    }
                }
                _ => {}
            }
            next += 1;
        }
    }
    matches!(throw.get(next), Some(LineToken::Other(open)) if open == "(").then_some(next + 1)
}

/// Whether the two thrown expressions differ only inside their message
/// argument (`new RangeError("limit " + max)` against
/// `new RangeError("limit ")`). The message is then unreadable on the side
/// with a non-literal operand, so a payload cannot be shown to separate the
/// versions.
fn message_argument_alone_differs(old: &[LineToken], new: &[LineToken]) -> bool {
    let (Some((old_start, old_end)), Some((new_start, new_end))) =
        (split_message_argument(old), split_message_argument(new))
    else {
        return false;
    };
    old.get(..old_start) == new.get(..new_start)
        && old.get(old_end..) == new.get(new_end..)
        && old.get(old_start..old_end) != new.get(new_start..new_end)
}

/// Whether both sides read the same message (`"unsupported currency"`
/// respelled as `"unsupported " + "currency"`): a rewrite, not a message
/// change, so the ladder's reading stands.
fn same_readable_message(old: Option<&str>, new: Option<&str>) -> bool {
    matches!((old, new), (Some(old), Some(new)) if old == new)
}

/// The thrown message of a `throw ...` / `Promise.reject(...)` token run: the
/// first argument of `new X(...)` / `X(...)`, or the thrown operand itself,
/// with adjacent `+` literals joined. `None` when any operand is not a
/// literal.
fn thrown_message(throw: &[LineToken]) -> Option<String> {
    let shape = thrown_message_shape(throw)?;
    shape.holes.is_empty().then(|| shape.pieces.concat())
}

/// A thrown message read as fixed text around interpolation holes: `pieces`
/// are the literal runs and `holes` the source of each `${...}` between
/// them, so `pieces.len() == holes.len() + 1`. A message without holes is
/// one piece.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MessageShape {
    pieces: Vec<String>,
    holes: Vec<String>,
}

impl MessageShape {
    /// Whether some filling of the holes makes the message equal `text`:
    /// the pieces occur in order, the first as a prefix and the last as a
    /// suffix. No filling is assumed beyond that, so `false` means no value
    /// of any hole can produce `text`.
    fn can_equal(&self, text: &str) -> bool {
        let Some((first, rest)) = self.pieces.split_first() else {
            return false;
        };
        let Some(mut remaining) = text.strip_prefix(first.as_str()) else {
            return false;
        };
        let Some((last, middle)) = rest.split_last() else {
            return remaining.is_empty();
        };
        for piece in middle {
            let Some(at) = remaining.find(piece.as_str()) else {
                return false;
            };
            remaining = &remaining[at + piece.len()..];
        }
        remaining.ends_with(last.as_str())
    }
}

fn thrown_message_shape(throw: &[LineToken]) -> Option<MessageShape> {
    let mut rest = throw.get(1..)?;
    if let Some(LineToken::Other(word)) = rest.first()
        && word == "("
    {
        rest = rest.get(1..)?;
        // `throw (log("a"), e)`: a top-level comma in the parentheses is
        // the sequence operator; the thrown value is the last operand.
        if has_top_level_comma(rest) {
            return None;
        }
    }
    if let [LineToken::Other(word), ..] = rest
        && word == "new"
    {
        rest = rest.get(1..)?;
    }
    // `Ident(` (or `a.b<T>(`) opens a constructor or factory call: read its
    // first argument, located as `split_message_argument` locates it.
    let mut called = false;
    if let Some(argument) = call_argument_start(rest, 0) {
        rest = rest.get(argument..)?;
        called = true;
    }
    let mut shape = MessageShape {
        pieces: vec![String::new()],
        holes: Vec::new(),
    };
    let mut expect_operand = true;
    for (index, token) in rest.iter().enumerate() {
        if expect_operand {
            match token {
                LineToken::Template {
                    pieces,
                    interpolations,
                } if !interpolations.is_empty() => {
                    let mut pieces = pieces.iter();
                    shape.pieces.last_mut()?.push_str(pieces.next()?);
                    shape.pieces.extend(pieces.cloned());
                    shape.holes.extend(interpolations.iter().cloned());
                }
                _ => shape.pieces.last_mut()?.push_str(literal_value(token)?),
            }
            expect_operand = false;
            continue;
        }
        match token {
            LineToken::Other(op) if op == "+" => expect_operand = true,
            // Only closers and `;` may follow: `throw ("a") + "b"` or
            // `new Error("a").stack` throws more than the literal read.
            LineToken::Other(end) if end == ")" => {
                // Up to the statement's `;` (a `}` after it closes a block,
                // not the thrown value).
                let tail = rest.get(index + 1..).unwrap_or_default();
                if !tail
                    .iter()
                    .take_while(|t| !matches!(t, LineToken::Other(c) if c == ";"))
                    .all(|t| matches!(t, LineToken::Other(c) if c == ")"))
                {
                    return None;
                }
                break;
            }
            LineToken::Other(end) if end == ";" => break,
            // Outside a call a comma is the sequence operator (`throw "x",
            // e`), and the thrown value is a later operand.
            LineToken::Other(comma) if comma == "," && called => break,
            _ => return None,
        }
    }
    (!expect_operand && shape.pieces.len() == shape.holes.len() + 1).then_some(shape)
}

/// Whether a top-level `,` comes before the `)` that closes the group
/// `tokens` opens inside.
fn has_top_level_comma(tokens: &[LineToken]) -> bool {
    let mut depth = 0usize;
    for token in tokens {
        match token {
            LineToken::Other(open) if open == "(" || open == "[" || open == "{" => depth += 1,
            LineToken::Other(close) if close == ")" || close == "]" || close == "}" => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            LineToken::Other(comma) if comma == "," && depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Built-in error classes whose `name` is their class name.
pub(super) const BUILTIN_ERROR_CLASSES: &[&str] = &[
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "ReferenceError",
    "EvalError",
    "URIError",
];

/// `String(err)` of a `throw ...` / `Promise.reject(...)` token run when
/// ripr knows it: a thrown primitive literal reads as its value, and
/// `new Error("m")` / `TypeError("m")` reads as `Error: m` / `TypeError: m`.
/// A user error class may set any `name`, and an empty message renders
/// without `: `, so both stay `None`.
fn thrown_string_form(throw: &[LineToken]) -> Option<String> {
    let message = thrown_message(throw)?;
    let mut rest = throw.get(1..)?;
    if let Some(LineToken::Other(word)) = rest.first()
        && word == "("
    {
        rest = rest.get(1..)?;
    }
    if let [LineToken::Other(word), ..] = rest
        && word == "new"
    {
        rest = rest.get(1..)?;
    }
    match rest {
        [LineToken::Literal(_), ..] => Some(message),
        [LineToken::Other(class), LineToken::Other(open), ..]
            if open == "(" && BUILTIN_ERROR_CLASSES.contains(&class.as_str()) =>
        {
            (!message.is_empty()).then(|| format!("{class}: {message}"))
        }
        _ => None,
    }
}

/// The messages of the errors that two `throw` statements of the project's own
/// error class construct (#23134).
pub(super) fn own_error_messages(
    root: &Path,
    file: &Path,
    old: &str,
    new: &str,
) -> Option<(String, String)> {
    own_error_message::own_error_messages(file, old, new, &|path| {
        crate::analysis::committed_source::read_source_bytes(root, path)
            .ok()
            .flatten()
            .and_then(super::decode_source_bytes)
    })
}

/// Whether an `exact_error_variant` assertion still pins the change under
/// rule 4 (and rule 10's message guard). `false` means it reads
/// `broad_error` / weak for this change.
pub(crate) fn error_payload_credits(
    payload: &TypeScriptErrorPayload,
    facts: &ErrorChangeFacts,
) -> bool {
    use TypeScriptErrorPayloadKind as Kind;
    // Jest and Vitest compare an object payload of `toThrow` by `message`.
    if facts.own_message_kept
        && matches!(payload.kind, Kind::ThrowsObject | Kind::RejectsThrowObject)
    {
        return false;
    }
    match payload.kind {
        Kind::ThrowsClass | Kind::RejectsThrowClass | Kind::ChaiThrowClass => {
            // Every thrown error is an `Error`, so this payload is a bare
            // `toThrow()` (RIPR-SPEC-0243 decision 6); only a primitive throw
            // on exactly one side, under the same guard, fails it there.
            if payload.expected.trim() == "Error" {
                return facts.primitive_throw_flips;
            }
            if payload.kind == Kind::ChaiThrowClass {
                // chai tests `instanceof`: only a swap of built-in siblings,
                // one of them pinned, is certain to separate the versions.
                return facts.builtin_sibling_swap_pinned(payload.expected.trim());
            }
            // The same class is thrown on both versions of a message change.
            !facts.message_only
        }
        Kind::ThrowsLiteral | Kind::RejectsThrowLiteral | Kind::ChaiThrowLiteral => {
            // A string is matched against the message alone, which a
            // class-only change leaves the same on both versions (#17989).
            if facts.builtin_class_only {
                return false;
            }
            // Jest, Vitest and chai match a string payload as a substring.
            let expected = string_literal_value(&payload.expected);
            if !facts.message_only {
                return !expected.is_some_and(|expected| {
                    facts.adds_throw_of_other_message(|message| message.contains(&expected))
                });
            }
            let Some(expected) = expected else {
                return false;
            };
            facts.separates(|message| message.contains(&expected))
        }
        Kind::ChaiThrowClassLiteral => {
            // chai passes only when the class and the message substring both
            // match, so a change to either one fails it. chai tests `instanceof`, so
            // only a swap of built-in sibling classes tells the versions apart
            // by class; any other class change (a subclass, an alias, `Error`)
            // passes on both, and only the message part can separate them.
            let Some((class, message)) = payload.expected.split_once(',') else {
                return false;
            };
            let Some(expected) = string_literal_value(message.trim()) else {
                return false;
            };
            if facts.builtin_sibling_swap_pinned(class.trim()) {
                return true;
            }
            facts.separates(|message| message.contains(&expected))
        }
        // Jest compares an object payload of `toThrow` by `message` alone,
        // which a class-only change leaves the same on both versions (#17989).
        // Vitest is read in [`vitest_object_never_matches`].
        Kind::ThrowsObject | Kind::RejectsThrowObject => !facts.builtin_class_only,
        // `toMatchObject` reads `name` off the rejected error, so only an
        // object that names it tells a class-only change apart (#17989).
        Kind::RejectsMatchObject => {
            !facts.builtin_class_only || object_has_top_level_key(&payload.expected, "name")
        }
        Kind::AssertThrowsObject
        | Kind::AssertRejectsObject
        | Kind::AvaThrowsObject
        | Kind::AvaThrowsAsyncObject => {
            exact_message::exact_message_payload_credits(&payload.expected, facts)
        }
        Kind::AssertThrowsContainsRegex | Kind::AssertRejectsContainsRegex => {
            let Some(literal) = plain_unanchored_regex_text(&payload.expected) else {
                return false;
            };
            // `node:assert` tests the regex against `String(err)`. Both
            // sides readable: the literal must sit in exactly one of them.
            // Both branches need the changed line to be the owner's only
            // throw site and the owner to call nothing that could throw
            // the pinned text itself.
            if !facts.sole_throw_site {
                return false;
            }
            if facts.separates_string_form(|candidate| candidate.contains(&literal)) {
                return true;
            }
            // The old side forwards a caught local, so only the new side is
            // readable. This line is the owner's only throw site, so a test
            // that passes on the old code reaches it, and the literal it
            // pins is absent from the new error: the test fails on the edit.
            facts.old_forwarded
                && facts
                    .new_string_form
                    .as_deref()
                    .is_some_and(|candidate| !candidate.contains(&literal))
        }
        Kind::ThrowsRegex | Kind::RejectsThrowRegex => {
            // Jest and Vitest test the regex against `error.message`, which
            // a class-only change leaves the same on both versions (#17989).
            if facts.builtin_class_only {
                return false;
            }
            if !facts.message_only {
                let other =
                    |matches: &dyn Fn(&str) -> bool| facts.adds_throw_of_other_message(matches);
                return !match (
                    plain_anchored_regex_text(&payload.expected),
                    plain_unanchored_regex_text(&payload.expected),
                ) {
                    (Some(whole), _) => other(&|message| message == whole),
                    (_, Some(part)) => other(&|message| message.contains(&part)),
                    _ => false,
                };
            }
            let Some(literal) = plain_anchored_regex_text(&payload.expected) else {
                return false;
            };
            // Jest and Vitest test the regex against `error.message`.
            facts.separates(|candidate| candidate == literal) || facts.separates_shape(&literal)
        }
        Kind::AssertThrowsRegex | Kind::AssertRejectsRegex => {
            // `String(err)` carries the class name, so a regex can still
            // tell a class-only change apart. A plain anchored one is
            // compared; a wider one credits only when it spells one of the
            // two class names (#17989).
            if facts.builtin_class_only {
                return match plain_anchored_regex_text(&payload.expected) {
                    Some(literal) => facts.separates_string_form(|candidate| candidate == literal),
                    None => facts.regex_names_changed_class(&payload.expected),
                };
            }
            if !facts.message_only {
                return true;
            }
            let Some(literal) = plain_anchored_regex_text(&payload.expected) else {
                return false;
            };
            // `node:assert` tests the regex against `String(err)`, so
            // `/^blank$/` never matches `Error: blank`.
            facts.separates_string_form(|candidate| candidate == literal)
        }
    }
}

/// Whether `payload` is a `toThrow` object that no version of the change can
/// satisfy: both sides construct a built-in error, or a project error class
/// that was followed to one, and the test file imports Vitest, where such an
/// assertion fails on both versions (#23033): Vitest 3.2
/// refuses a plain object as the expected value and Vitest 5 deep-compares the
/// thrown `Error` with it. Jest compares `message` alone.
pub(crate) fn vitest_object_never_matches(
    payload: &TypeScriptErrorPayload,
    facts: &ErrorChangeFacts,
    test: &TypeScriptTest,
) -> bool {
    matches!(
        payload.kind,
        TypeScriptErrorPayloadKind::ThrowsObject | TypeScriptErrorPayloadKind::RejectsThrowObject
    ) && (facts.own_error_read
        || facts.old_builtin_class.is_some() && facts.new_builtin_class.is_some())
        && test
            .imports_in_file
            .iter()
            .any(|import| import.source == "vitest")
}

/// Whether a `rejects.toMatchObject` payload lists no property that the edit
/// of the thrown error can move (#20319). It says so only for the error at
/// the throw site: the caller also asks `payload_is_owner_call`, since a
/// function between the owner and the test may replace that error.
pub(crate) fn matched_object_misses_edit(
    payload: &TypeScriptErrorPayload,
    facts: &ErrorChangeFacts,
) -> bool {
    payload.kind == TypeScriptErrorPayloadKind::RejectsMatchObject
        && facts
            .moved_error_keys
            .as_ref()
            .is_some_and(|keys| !keys.listed_in(&payload.expected))
}

/// The value of a single string-literal source text.
pub(crate) fn string_literal_value(text: &str) -> Option<String> {
    match tokenize(text)?.as_slice() {
        [LineToken::Literal(value)] => Some(value.clone()),
        _ => None,
    }
}

/// Whether an object literal's source has `key` as a top-level property.
/// `false` for text ripr cannot tokenize.
fn object_has_top_level_key(text: &str, key: &str) -> bool {
    let Some(tokens) = tokenize(text) else {
        return false;
    };
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            LineToken::Other(open) if open == "{" || open == "[" || open == "(" => depth += 1,
            LineToken::Other(close) if close == "}" || close == "]" || close == ")" => {
                depth = depth.saturating_sub(1);
            }
            LineToken::Other(name) | LineToken::Literal(name)
                if depth == 1
                    && name == key
                    && matches!(tokens.get(index + 1), Some(LineToken::Other(colon)) if colon == ":") =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The string value of the `message` property of an all-literal object.
fn object_message_value(text: &str) -> Option<String> {
    let tokens = tokenize(text)?;
    // Only a top-level key counts: `{ cause: { message: "x" } }` does not.
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            LineToken::Other(open) if open == "{" || open == "[" || open == "(" => depth += 1,
            LineToken::Other(close) if close == "}" || close == "]" || close == ")" => {
                depth = depth.checked_sub(1)?;
            }
            // A key may be bare or quoted (`{ "message": "..." }`).
            LineToken::Other(key) | LineToken::Literal(key)
                if depth == 1
                    && key == "message"
                    && matches!(tokens.get(index + 1), Some(LineToken::Other(colon)) if colon == ":") =>
            {
                return literal_value(tokens.get(index + 2)?).map(str::to_string);
            }
            _ => {}
        }
    }
    None
}

/// The literal text an unanchored regex `/text/` searches for: no flags but
/// `u` and no metacharacter or escape, so it is a plain substring test.
pub(crate) fn plain_unanchored_regex_text(text: &str) -> Option<String> {
    let (pattern, flags) = split_regex_literal(text)?;
    if !flags.chars().all(|flag| flag == 'u') || pattern.is_empty() {
        return None;
    }
    pattern
        .chars()
        .all(|ch| {
            !matches!(
                ch,
                '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$'
            ) && !ch.is_control()
        })
        .then(|| pattern.to_string())
}

/// The literal text an anchored regex matches when its pattern between `^`
/// and `$` holds no metacharacters other than escapes.
pub(crate) fn plain_anchored_regex_text(text: &str) -> Option<String> {
    let (pattern, flags) = split_regex_literal(text)?;
    // `i` and `m` widen what a literal pattern matches; ripr compares it
    // as plain text only without them.
    if !flags.chars().all(|flag| flag == 'u') {
        return None;
    }
    let inner = pattern.strip_prefix('^')?.strip_suffix('$')?;
    let mut literal = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let escaped = chars.next()?;
                // `\d`, `\w`, `\s` and friends are classes, not literals.
                if escaped.is_ascii_alphanumeric() {
                    return None;
                }
                literal.push(escaped);
            }
            '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$' => {
                return None;
            }
            _ => literal.push(ch),
        }
    }
    Some(literal)
}

/// `true` when the test's error assertion pins the changed throw but its
/// payload's callback does not call the edited owner (#19535).
pub(crate) fn test_error_payload_callback_mismatch_owner(
    test: &super::types::TypeScriptTest,
    owner_name: &str,
    owner_aliases: &[&str],
) -> bool {
    test.assertions.iter().any(|assertion| {
        assertion.error_payload.is_some()
            && assertion.observed_expression.is_some()
            && matches!(
                payload_call_reach_owner(
                    &test.body_text,
                    assertion.observed_expression.as_deref(),
                    owner_name,
                    owner_aliases,
                    &|name| {
                        test.imports_in_file
                            .iter()
                            .any(|import| import.local == name)
                    },
                ),
                PayloadCallReach::ConfirmedMiss
            )
    })
}

mod exact_message;
mod match_object_keys;
mod other_throw_sites;

#[cfg(test)]
mod tests;
