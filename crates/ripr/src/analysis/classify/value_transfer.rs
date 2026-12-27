//! Bounded, typed, conservative value transfer from exact test inputs
//! (#3295, P3 of #3215).
//!
//! The classifier receives exact input literals from related test
//! calls (`owner_call_parameter_values`). This module evaluates a
//! single-line `let` initializer over those inputs when — and only
//! when — every operation in the chain is one of the explicitly
//! implemented deterministic families:
//!
//! - `str::find` / `rfind`, `str::len`, `str::starts_with` /
//!   `ends_with` / `contains`, `str::strip_prefix` / `strip_suffix`
//! - `chars().next()` / `chars().next_back()`
//! - `char::len_utf8`
//! - `Option::map_or` with an evaluated bounded default and the identity closure
//!   (`|idx| idx`, `|c| c`), plus typed eager `Option::unwrap_or`
//! - `checked_add` / `checked_sub` on exact integers
//! - bounded string slicing from exact indices on established UTF-8
//!   boundaries
//! - exact integer arithmetic (`+ - * / %`) over exact indices, plus
//!   `split_whitespace().count()` and `chars().count()`
//!   (#9637). These families are credit-only: see `CREDIT_ONLY_OPERATIONS`.
//!
//! Literal-driven match arms are NOT an evaluated family: their arms
//! feed sinks, not comparison operands (RIPR-SPEC-0158 Non-Goals).

//! Every other shape fails closed to `Unsupported` naming the earliest
//! edge. No value ever becomes exact from token resemblance, an oracle
//! expectation, or a runtime result.

use std::collections::BTreeMap;

/// One typed value in the bounded transfer lattice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TypedValue {
    Str(String),
    Char(char),
    Bool(bool),
    /// A non-negative exact integer (indices, lengths).
    Index(usize),
    OptIndex(Option<usize>),
    OptChar(Option<char>),
    OptStr(Option<String>),
    /// The char sequence produced by `chars()`; only `next()` /
    /// `next_back()` consume it.
    CharSeq(Vec<char>),
    /// The words `split_whitespace()` yields; only `count()` consumes them.
    Words(Vec<String>),
}

impl TypedValue {
    /// Canonical rendering used for exact-value comparison: decimal
    /// for indices, Rust literal forms for char/str, `none` for the
    /// empty option. Two operands observed equal compare equal here.
    pub(crate) fn render(&self) -> String {
        match self {
            TypedValue::Str(value) => format!("\"{value}\""),
            TypedValue::Char(value) => format!("'{value}'"),
            TypedValue::Bool(value) => value.to_string(),
            TypedValue::Index(value) => value.to_string(),
            TypedValue::OptIndex(None) | TypedValue::OptChar(None) | TypedValue::OptStr(None) => {
                "none".to_string()
            }
            TypedValue::CharSeq(chars) => chars.iter().collect::<String>(),
            TypedValue::Words(words) => format!("words{words:?}"),
            TypedValue::OptIndex(Some(value)) => value.to_string(),
            TypedValue::OptChar(Some(value)) => format!("'{value}'"),
            TypedValue::OptStr(Some(value)) => format!("\"{value}\""),
        }
    }
}

/// One provenance step: the operation that produced a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EvalStep {
    pub(crate) operation: String,
    pub(crate) detail: String,
}

/// The bounded evaluation outcome for one initializer under one exact
/// input row (#3295 evidence contract).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EvalOutcome {
    Exact {
        value: TypedValue,
        provenance: Vec<EvalStep>,
    },
    /// The chain names an operation ripr does not evaluate; the
    /// earliest edge is named, never skipped.
    Unsupported { earliest_edge: String },
    /// A slicing boundary is not on a UTF-8 char boundary.
    InvalidBoundary { reason: String },
}

/// Bound the chain length and literal size; the limits are disclosed
/// through `Unsupported` rather than silently truncating.
const MAX_CHAIN_STEPS: usize = 8;
const MAX_LITERAL_BYTES: usize = 512;

/// Exact inputs keyed by parameter name (the literal source text).
pub(crate) type ExactInputs = BTreeMap<String, String>;

/// Evaluate a single-line `let` initializer over the exact inputs.
pub(crate) fn evaluate_initializer(initializer: &str, inputs: &ExactInputs) -> EvalOutcome {
    let text = initializer.trim().trim_end_matches(';').trim();
    if text.len() > MAX_LITERAL_BYTES {
        return unsupported("initializer exceeds the bounded literal size");
    }
    let mut steps = Vec::new();
    match eval_expression(text, inputs, &mut steps) {
        Ok(value) => EvalOutcome::Exact {
            value,
            provenance: steps,
        },
        Err(outcome) => outcome,
    }
}

/// #10479: whether the expression rewrites a constant value the analyzer
/// reads on its own.
///
/// Such an expression is an arithmetic operator between two operands over
/// constants: no field read, no call, no index and no string among the
/// operands. Its value is the analyzer's to read — the fold reads it, or
/// fails to — and the owner's value flow says nothing about the value an
/// assertion pins: a pin that observes the owner's whole return value cannot
/// tell an equal value from a changed one (RIPR-SPEC-0158). A field read, a
/// call, an index or a string makes the value something else, and the pin
/// keeps its authority there.
pub(super) fn constant_value_rewrite(expression: &str) -> bool {
    if expression.contains('"') || expression.contains('\'') {
        return false;
    }
    let text = expression.trim();
    if text.is_empty() || text.contains('.') || text.contains('[') {
        return false;
    }
    if names_a_call(text) {
        return false;
    }
    operator_between_operands(text)
}

/// Whether the text spells a call: an identifier immediately followed by `(`.
fn names_a_call(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        *byte == b'('
            && index > 0
            && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_')
    })
}

/// Whether the text carries an arithmetic operator between two operands: a
/// leading sign is not a rewrite.
fn operator_between_operands(text: &str) -> bool {
    let mut operand = false;
    for byte in text.bytes() {
        match byte {
            b'+' | b'-' | b'*' | b'/' | b'%' => {
                if operand {
                    return true;
                }
                operand = false;
            }
            b' ' | b'\t' | b'\r' | b'\n' | b'(' | b')' => {}
            _ => operand = true,
        }
    }
    false
}

/// The folded decimal value of a literal-only integer expression (#10479):
/// plain decimal literals joined by `+ - * / %` and parentheses, with no
/// names, suffixes, signs or method calls. A bare literal is not an
/// expression to fold, and an overflow, an
/// underflow, a division by zero or a result at the arithmetic bound answers
/// `None` through [`evaluate_initializer`]'s fail-closed arithmetic. The
/// unwritten integer type could change a result beyond that bound.
pub(crate) fn fold_literal_integer(expression: &str) -> Option<String> {
    let text = expression.trim().trim_end_matches([',', ';']).trim();
    let literal_only = text
        .chars()
        .all(|ch| ch.is_ascii_digit() || ch.is_whitespace() || "+-*/%()".contains(ch));
    let has_operator = text.contains(['+', '-', '*', '/', '%']);
    if !literal_only || !has_operator {
        return None;
    }
    match evaluate_initializer(text, &ExactInputs::new()) {
        EvalOutcome::Exact {
            value: TypedValue::Index(folded),
            ..
        } => Some(folded.to_string()),
        _ => None,
    }
}

/// The exact value of a product of non-negative integers (#9329): factors
/// joined by `*`, each a plain decimal literal or an identifier bound in
/// `inputs` to a plain decimal. Nothing else is read: no parentheses, sums,
/// casts, suffixes or method calls. The product is checked against `max`
/// (the result type's largest value), so an overflow answers `None` instead
/// of a wrapped or clamped value. This is a separate entry from
/// [`evaluate_initializer`]: it never changes what a `let` initializer
/// evaluates to.
pub(crate) fn evaluate_integer_product(
    expression: &str,
    inputs: &ExactInputs,
    max: u128,
) -> Option<u128> {
    let mut product: u128 = 1;
    for factor in expression.trim().split('*') {
        let factor = factor.trim();
        let digits = if factor.chars().all(|ch| ch.is_ascii_digit()) {
            factor
        } else if is_identifier(factor) {
            inputs.get(factor)?.as_str()
        } else {
            return None;
        };
        if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        product = product.checked_mul(digits.parse::<u128>().ok()?)?;
        if product > max {
            return None;
        }
    }
    Some(product)
}

type EvalResult = Result<TypedValue, EvalOutcome>;

fn unsupported(edge: &str) -> EvalOutcome {
    EvalOutcome::Unsupported {
        earliest_edge: edge.to_string(),
    }
}

fn eval_expression(text: &str, inputs: &ExactInputs, steps: &mut Vec<EvalStep>) -> EvalResult {
    if steps.len() >= MAX_CHAIN_STEPS {
        return Err(unsupported("chain depth exceeds the bounded step limit"));
    }
    if let Some(literal) = parse_str_literal(text) {
        return Ok(TypedValue::Str(literal));
    }
    if let Some(literal) = parse_char_literal(text) {
        return Ok(TypedValue::Char(literal));
    }
    if let Some(value) = parse_index_literal(text) {
        return Ok(TypedValue::Index(value));
    }
    if let Some(boolean) = match text {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    } {
        return Ok(TypedValue::Bool(boolean));
    }
    // A bare identifier is exact only when it names an exact input.
    if is_identifier(text) {
        return match inputs.get(text) {
            Some(literal) => eval_expression(literal, inputs, steps),
            None => Err(unsupported(&format!(
                "identifier `{text}` is not one of the exact inputs"
            ))),
        };
    }
    if let Some(outcome) = eval_if_else(text, inputs, steps) {
        return outcome;
    }
    if text.starts_with("if ") {
        // An `if` expression with trailing text is not a binary operation.
        return Err(unsupported(&format!(
            "expression `{text}` is not a supported operation chain"
        )));
    }
    if let Some(outcome) = eval_arithmetic(text, inputs, steps) {
        return outcome;
    }
    if let Some(outcome) = eval_slicing(text, inputs, steps) {
        return outcome;
    }
    eval_method_chain(text, inputs, steps)
}

/// Operation families added for #9637. They may close a boundary through an
/// observed equality row (credit) but never name a missing input, so a
/// consumer that would otherwise turn "no row lands on the boundary" into a
/// repair signal treats a chain using one as unknown instead.
pub(crate) const CREDIT_ONLY_OPERATIONS: [&str; 8] = [
    "arith",
    "split_whitespace",
    "count",
    "trim",
    "trim_start",
    "trim_end",
    "to_lowercase",
    "to_uppercase",
];

/// Results above this bound fail closed: the unwritten integer type of a
/// literal-only expression could change the answer beyond it.
const ARITHMETIC_LIMIT: usize = (1 << 31) - 1;

/// Exact integer arithmetic (`+ - * / %`) over two exact `Index` operands
/// (`data.len() % 2`, `2 + 2`, `(n + 1) * 2`). The split is at the lowest
/// precedence, rightmost top-level operator, outside literals and brackets.
/// A leading sign, a non-index operand, an overflow, an underflow, a
/// division by zero, or a result at or beyond `ARITHMETIC_LIMIT` (below `i32::MAX`) fails closed.
/// `None` means the text has no top-level binary operator and is some other
/// shape.
fn eval_arithmetic(
    text: &str,
    inputs: &ExactInputs,
    steps: &mut Vec<EvalStep>,
) -> Option<EvalResult> {
    let mut depth = 0usize;
    let mut literal: Option<char> = None;
    let mut escaped = false;
    let mut additive: Option<usize> = None;
    let mut multiplicative: Option<usize> = None;
    let mut seen_significant = false;
    let mut outer_group_closes_at: Option<usize> = None;
    for (at, character) in text.char_indices() {
        if let Some(quote) = literal {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                literal = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => literal = Some(character),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && outer_group_closes_at.is_none() && text.starts_with('(') {
                    outer_group_closes_at = Some(at);
                }
            }
            '+' | '-' | '*' | '/' | '%' if depth == 0 => {
                if !seen_significant {
                    return Some(Err(unsupported(&format!(
                        "expression `{text}` starts with an operator"
                    ))));
                }
                let slot = if matches!(character, '+' | '-') {
                    &mut additive
                } else {
                    &mut multiplicative
                };
                *slot = Some(at);
            }
            _ => {}
        }
        if !character.is_whitespace() {
            seen_significant = true;
        }
    }
    let Some(at) = additive.or(multiplicative) else {
        // `(expr)` whose first group spans the whole text.
        return (outer_group_closes_at == Some(text.len().saturating_sub(1)) && text.len() >= 2)
            .then(|| eval_expression(text[1..text.len() - 1].trim(), inputs, steps));
    };
    let operator = text[at..].chars().next()?;
    let left_text = text[..at].trim();
    let right_text = text[at + 1..].trim();
    if left_text.is_empty()
        || right_text.is_empty()
        || left_text.ends_with(['+', '-', '*', '/', '%'])
        || right_text.starts_with(['+', '-', '*', '/', '%'])
    {
        return Some(Err(unsupported(&format!(
            "expression `{text}` is not a binary integer operation"
        ))));
    }
    let mut operand = |operand: &str| match eval_expression(operand, inputs, steps) {
        Ok(TypedValue::Index(value)) if value < ARITHMETIC_LIMIT => Ok(value),
        Ok(other) => Err(unsupported(&format!(
            "operand `{operand}` is {} where integer arithmetic needs an exact bounded integer",
            other.render()
        ))),
        Err(outcome) => Err(outcome),
    };
    let left = match operand(left_text) {
        Ok(value) => value,
        Err(outcome) => return Some(Err(outcome)),
    };
    let right = match operand(right_text) {
        Ok(value) => value,
        Err(outcome) => return Some(Err(outcome)),
    };
    let result = match operator {
        '+' => left.checked_add(right),
        '-' => left.checked_sub(right),
        '*' => left.checked_mul(right),
        '/' => left.checked_div(right),
        '%' => left.checked_rem(right),
        _ => None,
    };
    let Some(result) = result.filter(|value| *value < ARITHMETIC_LIMIT) else {
        return Some(Err(unsupported(&format!(
            "`{left} {operator} {right}` overflows, underflows or divides by zero"
        ))));
    };
    steps.push(EvalStep {
        operation: "arith".to_string(),
        detail: format!("{left} {operator} {right}"),
    });
    Some(Ok(TypedValue::Index(result)))
}

fn eval_method_chain(text: &str, inputs: &ExactInputs, steps: &mut Vec<EvalStep>) -> EvalResult {
    // Split into receiver and trailing method-call segments on '.',
    // skipping dots inside string and char literals (`"a.b".len()` is
    // one receiver, not three segments).
    let mut segments: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut literal: Option<char> = None;
    let mut escaped = false;
    for (at, character) in text.char_indices() {
        if let Some(quote) = literal {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                literal = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => literal = Some(character),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '.' if depth == 0 => {
                segments.push(&text[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    segments.push(&text[start..]);
    if segments.len() < 2 {
        return Err(unsupported(&format!(
            "expression `{text}` is not a supported operation chain"
        )));
    }
    // A `?` try operator is never evaluated: the chain may propagate
    // `None`/`Err`, so the value is statically unknown. Report the
    // complete operation instead of a fragment of the final segment
    // (#1724 review: `rest.rfind(close)?` reported `close)?`).
    if segments
        .iter()
        .skip(1)
        .any(|segment| segment.trim_end().ends_with('?'))
    {
        return Err(unsupported(&format!(
            "expression `{text}` is not a supported operation chain"
        )));
    }
    let mut value = eval_expression(segments[0], inputs, steps)?;
    for segment in &segments[1..] {
        value = apply_method(value, segment, inputs, steps)?;
    }
    Ok(value)
}

fn apply_method(
    receiver: TypedValue,
    segment: &str,
    inputs: &ExactInputs,
    steps: &mut Vec<EvalStep>,
) -> EvalResult {
    if steps.len() >= MAX_CHAIN_STEPS {
        return Err(unsupported("chain depth exceeds the bounded step limit"));
    }
    let (name, argument) = match segment.split_once('(') {
        Some((name, rest)) => {
            let argument = rest.strip_suffix(')').unwrap_or(rest);
            (name, argument.trim())
        }
        None => (segment, ""),
    };
    // Reject an unknown family before evaluating its arguments so the
    // named edge is the unsupported method itself, not its argument.
    const EVALUATED_METHODS: [&str; 23] = [
        "rfind",
        "find",
        "len",
        "starts_with",
        "ends_with",
        "contains",
        "strip_prefix",
        "strip_suffix",
        "map_or",
        "unwrap_or",
        "len_utf8",
        "checked_add",
        "checked_sub",
        "chars",
        "next",
        "next_back",
        "split_whitespace",
        "count",
        "trim",
        "trim_start",
        "trim_end",
        "to_lowercase",
        "to_uppercase",
    ];
    if !EVALUATED_METHODS.contains(&name) {
        return Err(unsupported(&format!(
            "method `.{name}({argument})` is not an evaluated operation family"
        )));
    }
    if name == "map_or" {
        return eval_map_or(receiver, argument, inputs, steps);
    }
    if name == "unwrap_or" {
        let default = eval_expression(argument, inputs, steps)?;
        return option_default(receiver, default, argument, "unwrap_or", steps);
    }
    let evaluated_argument = if argument.is_empty() {
        None
    } else {
        Some(eval_expression(argument, inputs, steps)?)
    };
    let receiver_render = receiver.render();
    let detail = format!(
        "{name}({}) on {}",
        evaluated_argument
            .as_ref()
            .map_or(String::new(), TypedValue::render),
        receiver_render
    );
    let next = match (receiver, name, evaluated_argument) {
        (TypedValue::Str(haystack), "rfind", Some(TypedValue::Char(needle))) => {
            TypedValue::OptIndex(haystack.rfind(needle))
        }
        (TypedValue::Str(haystack), "rfind", Some(TypedValue::Str(needle))) => {
            TypedValue::OptIndex(haystack.rfind(needle.as_str()))
        }
        (TypedValue::Str(haystack), "find", Some(TypedValue::Char(needle))) => {
            TypedValue::OptIndex(haystack.find(needle))
        }
        (TypedValue::Str(haystack), "find", Some(TypedValue::Str(needle))) => {
            TypedValue::OptIndex(haystack.find(needle.as_str()))
        }
        (TypedValue::Str(value), "len", None) => TypedValue::Index(value.len()),
        (TypedValue::Str(value), "split_whitespace", None) => {
            TypedValue::Words(value.split_whitespace().map(str::to_string).collect())
        }
        // Normalizers (#10838): exact over a literal row, so a trimmed or
        // case-folded local resolves to the value the equality compares.
        (TypedValue::Str(value), "trim", None) => TypedValue::Str(value.trim().to_string()),
        (TypedValue::Str(value), "trim_start", None) => {
            TypedValue::Str(value.trim_start().to_string())
        }
        (TypedValue::Str(value), "trim_end", None) => TypedValue::Str(value.trim_end().to_string()),
        (TypedValue::Str(value), "to_lowercase", None) => TypedValue::Str(value.to_lowercase()),
        (TypedValue::Str(value), "to_uppercase", None) => TypedValue::Str(value.to_uppercase()),
        (TypedValue::Words(words), "count", None) => TypedValue::Index(words.len()),
        (TypedValue::CharSeq(chars), "count", None) => TypedValue::Index(chars.len()),
        (TypedValue::Str(value), "starts_with", Some(TypedValue::Str(prefix))) => {
            TypedValue::Bool(value.starts_with(&prefix))
        }
        (TypedValue::Str(value), "ends_with", Some(TypedValue::Str(suffix))) => {
            TypedValue::Bool(value.ends_with(&suffix))
        }
        (TypedValue::Str(value), "contains", Some(TypedValue::Str(needle))) => {
            TypedValue::Bool(value.contains(&needle))
        }
        (TypedValue::Str(value), "contains", Some(TypedValue::Char(needle))) => {
            TypedValue::Bool(value.contains(needle))
        }
        (TypedValue::Str(value), "strip_prefix", Some(TypedValue::Str(prefix))) => {
            TypedValue::OptStr(value.strip_prefix(&prefix).map(str::to_string))
        }
        (TypedValue::Str(value), "strip_suffix", Some(TypedValue::Str(suffix))) => {
            TypedValue::OptStr(value.strip_suffix(&suffix).map(str::to_string))
        }
        (TypedValue::Char(value), "len_utf8", None) => TypedValue::Index(value.len_utf8()),
        (TypedValue::Str(value), "chars", None) => TypedValue::CharSeq(value.chars().collect()),
        (TypedValue::CharSeq(chars), "next", None) => TypedValue::OptChar(chars.first().copied()),
        (TypedValue::CharSeq(chars), "next_back", None) => {
            TypedValue::OptChar(chars.last().copied())
        }
        // checked arithmetic on exact indices
        (TypedValue::Index(left), "checked_add", Some(TypedValue::Index(right))) => {
            TypedValue::OptIndex(left.checked_add(right))
        }
        (TypedValue::Index(left), "checked_sub", Some(TypedValue::Index(right))) => {
            TypedValue::OptIndex(left.checked_sub(right))
        }
        // The family is evaluated but the receiver (or argument) type
        // is not one of its operand shapes — name the mismatch, not the
        // family (#3295 review).
        _ => {
            return Err(unsupported(&format!(
                "method `.{name}({argument})` receiver {receiver_render} is not an evaluated operand shape"
            )));
        }
    };
    steps.push(EvalStep {
        operation: name.to_string(),
        detail,
    });
    Ok(next)
}

/// `if flag { A } else { B }` (or `if !flag`) over an exact boolean input:
/// the taken arm is evaluated and the other is never read. The condition
/// must be one identifier bound to a `true`/`false` input; any other
/// condition shape, a missing `else`, or trailing text fails closed.
fn eval_if_else(text: &str, inputs: &ExactInputs, steps: &mut Vec<EvalStep>) -> Option<EvalResult> {
    let rest = text.strip_prefix("if ")?;
    let open = rest.find('{')?;
    let condition = rest[..open].trim();
    let (negated, flag) = match condition.strip_prefix('!') {
        Some(flag) => (true, flag.trim()),
        None => (false, condition),
    };
    if !is_identifier(flag) {
        return None;
    }
    let (then_arm, after_then) = take_braced(&rest[open..])?;
    let after_else = after_then.trim_start().strip_prefix("else")?.trim_start();
    let (else_arm, tail) = take_braced(after_else)?;
    if !tail.trim().is_empty() {
        return None;
    }
    let taken = match eval_expression(flag, inputs, &mut Vec::new()) {
        Ok(TypedValue::Bool(value)) => value != negated,
        Ok(_) => {
            return Some(Err(unsupported(&format!(
                "if condition `{flag}` is not a boolean input"
            ))));
        }
        Err(outcome) => return Some(Err(outcome)),
    };
    steps.push(EvalStep {
        operation: "if_else".to_string(),
        detail: format!(
            "`{condition}` selects the {} arm",
            if taken { "then" } else { "else" }
        ),
    });
    let arm = if taken { then_arm } else { else_arm };
    Some(eval_expression(arm.trim(), inputs, steps))
}

/// The inside of the leading `{ ... }` block and the text after it.
/// String literals are skipped so a brace inside one does not close it.
fn take_braced(text: &str) -> Option<(&str, &str)> {
    let body = text.strip_prefix('{')?;
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut skip_to = 0usize;
    for (at, character) in body.char_indices() {
        if at < skip_to {
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            // A char literal (`'}'`, `'{'`, `'\''`) is skipped whole; a
            // lifetime has no closing quote two characters on.
            '\'' => {
                let rest = &body[at + 1..];
                let width = if rest.starts_with('\\') {
                    rest.get(2..)
                        .and_then(|tail| tail.find('\''))
                        .map(|n| n + 3)
                } else {
                    let mut chars = rest.chars();
                    chars
                        .next()
                        .filter(|_| chars.next() == Some('\''))
                        .map(|first| first.len_utf8() + 1)
                };
                if let Some(width) = width {
                    skip_to = at + 1 + width;
                }
            }
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&body[..at], &body[at + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// `Option::map_or(default, |param| param)`: the default must evaluate
/// before selecting either option arm, as it does in Rust.
fn eval_map_or(
    receiver: TypedValue,
    argument: &str,
    inputs: &ExactInputs,
    steps: &mut Vec<EvalStep>,
) -> EvalResult {
    let Some((default_text, closure_text)) = split_call_arguments(argument) else {
        return Err(unsupported(
            "map_or requires a default and identity closure",
        ));
    };
    // Rust evaluates the eager default even on Some, before invoking the closure.
    let default = eval_expression(default_text.trim(), inputs, steps)?;
    let identity = closure_text
        .trim()
        .strip_prefix('|')
        .and_then(|rest| rest.split_once('|'))
        .map(|(parameter, body)| (parameter.trim(), body.trim().trim_end_matches(';').trim()));
    let Some((parameter, body)) = identity else {
        return Err(unsupported(
            "map_or closure is not the supported identity form",
        ));
    };
    if !is_identifier(parameter) || body != parameter {
        return Err(unsupported(
            "map_or closure body is not the identity (only `|p| p` is evaluated)",
        ));
    }
    option_default(receiver, default, default_text.trim(), "map_or", steps)
}

/// Both supported option consumers evaluate the eager default once and require
/// its type to agree with the option's intrinsic element, including on Some.
fn option_default(
    receiver: TypedValue,
    default: TypedValue,
    default_source: &str,
    operation: &str,
    steps: &mut Vec<EvalStep>,
) -> EvalResult {
    if steps.len() >= MAX_CHAIN_STEPS {
        return Err(unsupported("chain depth exceeds the bounded step limit"));
    }
    let receiver_text = receiver.render();
    let absent = matches!(
        &receiver,
        TypedValue::OptIndex(None) | TypedValue::OptChar(None) | TypedValue::OptStr(None)
    );
    let default_text = default.render();
    let value = match (receiver, default) {
        (TypedValue::OptIndex(value), TypedValue::Index(default)) => {
            TypedValue::Index(value.unwrap_or(default))
        }
        (TypedValue::OptChar(value), TypedValue::Char(default)) => {
            TypedValue::Char(value.unwrap_or(default))
        }
        (TypedValue::OptStr(value), TypedValue::Str(default)) => {
            TypedValue::Str(value.unwrap_or(default))
        }
        _ => {
            return Err(unsupported(&format!(
                "{operation} receiver and default do not have matching option element types"
            )));
        }
    };
    steps.push(EvalStep {
        operation: operation.to_string(),
        detail: if operation == "map_or" {
            if absent {
                format!("default {default_source} over none, default {default_text}")
            } else {
                format!(
                    "identity closure over {}, default {default_source}",
                    value.render()
                )
            }
        } else {
            format!("{receiver_text} with eager default {default_text}")
        },
    });
    Ok(value)
}

/// `&receiver[start..end]` / `&receiver[..end]` / `&receiver[start..]`
/// from exact indices; a boundary not on a char boundary is an
/// explicit `InvalidBoundary`, matching Rust's slice panic semantics
/// without executing them.
fn eval_slicing(text: &str, inputs: &ExactInputs, steps: &mut Vec<EvalStep>) -> Option<EvalResult> {
    let stripped = text
        .strip_prefix('&')
        .map(str::trim_start)
        .unwrap_or(text.trim_start());
    if !stripped.contains("..") {
        return None;
    }
    let (receiver_text, range) = stripped.split_once('[')?;
    let (start_text, end_text) = range.split_once("..")?;
    let end_text = end_text.strip_suffix(']').unwrap_or(end_text);
    let receiver = match eval_expression(receiver_text.trim(), inputs, steps) {
        Ok(TypedValue::Str(value)) => value,
        Ok(other) => {
            return Some(Err(unsupported(&format!(
                "slicing receiver {} is not a string",
                other.render()
            ))));
        }
        Err(outcome) => return Some(Err(outcome)),
    };
    let start = if start_text.trim().is_empty() {
        0
    } else {
        match eval_expression(start_text.trim(), inputs, steps) {
            Ok(TypedValue::Index(value)) => value,
            _ => return Some(Err(unsupported("slice start is not an exact index"))),
        }
    };
    let end = if end_text.trim().is_empty() {
        receiver.len()
    } else {
        match eval_expression(end_text.trim(), inputs, steps) {
            Ok(TypedValue::Index(value)) => value,
            _ => return Some(Err(unsupported("slice end is not an exact index"))),
        }
    };
    // Range relations first: `is_char_boundary` is false for any
    // index beyond `len`, so the boundary check alone would name the
    // wrong cause for an out-of-range or inverted slice.
    if start > end {
        return Some(Err(EvalOutcome::InvalidBoundary {
            reason: format!("slice [{start}..{end}] is inverted"),
        }));
    }
    if end > receiver.len() {
        return Some(Err(EvalOutcome::InvalidBoundary {
            reason: format!(
                "slice end {end} is out of range for \"{receiver}\" (len {})",
                receiver.len()
            ),
        }));
    }
    if !receiver.is_char_boundary(start) || !receiver.is_char_boundary(end) {
        return Some(Err(EvalOutcome::InvalidBoundary {
            reason: format!(
                "slice [{start}..{end}] is not a valid UTF-8 boundary of \"{receiver}\""
            ),
        }));
    }
    steps.push(EvalStep {
        operation: "index".to_string(),
        detail: format!("&[{start}..{end}] of \"{}\"", receiver),
    });
    Some(Ok(TypedValue::Str(receiver[start..end].to_string())))
}

/// Split a two-argument call list at the top-level comma.
fn split_call_arguments(argument: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut literal: Option<char> = None;
    let mut escaped = false;
    for (at, character) in argument.char_indices() {
        if let Some(quote) = literal {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                literal = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => literal = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return Some((&argument[..at], &argument[at + 1..])),
            _ => {}
        }
    }
    None
}

/// Parse a Rust string literal. The common escape grammar is
/// implemented exactly; any other escape, a raw/byte-string prefix, or
/// an over-size literal fails closed (`None`) so the value never
/// becomes a wrong exact (#3295 review: a misparsed `\n` fabricated
/// byte indices end to end).
fn parse_str_literal(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with('r') || trimmed.starts_with('b') {
        return None;
    }
    let inner = trimmed.strip_prefix('"')?.strip_suffix('"')?;
    let mut parsed = String::new();
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            parsed.push(character);
            continue;
        }
        let escaped = chars.next()?;
        match escaped {
            'n' => parsed.push('\n'),
            't' => parsed.push('\t'),
            'r' => parsed.push('\r'),
            '0' => parsed.push('\0'),
            '\\' => parsed.push('\\'),
            '"' => parsed.push('"'),
            '\'' => parsed.push('\''),
            'x' => {
                let high = chars.next()?.to_digit(16)?;
                let low = chars.next()?.to_digit(16)?;
                let byte = u8::try_from(high * 16 + low).ok()?;
                // Only ASCII byte escapes are valid in a &str literal;
                // anything above is a compile error and fails closed.
                if byte > 0x7f {
                    return None;
                }
                parsed.push(byte as char);
            }
            'u' => {
                let open = chars.next()?;
                if open != '{' {
                    return None;
                }
                let mut digits = String::new();
                loop {
                    let next = chars.next()?;
                    if next == '}' {
                        break;
                    }
                    // Rust's unicode escape accepts at most six hex
                    // digits; reject the seventh instead of parsing it.
                    if !next.is_ascii_hexdigit() || digits.len() >= 6 {
                        return None;
                    }
                    digits.push(next);
                }
                let code = u32::from_str_radix(&digits, 16).ok()?;
                parsed.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    if parsed.len() > MAX_LITERAL_BYTES {
        return None;
    }
    Some(parsed)
}

fn parse_char_literal(text: &str) -> Option<char> {
    let trimmed = text.trim();
    let inner = trimmed.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut chars = inner.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    match first {
        // The common escape grammar, mirroring `parse_str_literal`;
        // anything else fails closed.
        '\\' => match inner.chars().nth(1)? {
            'n' => Some('\n'),
            't' => Some('\t'),
            'r' => Some('\r'),
            '0' => Some('\0'),
            '\\' => Some('\\'),
            '\'' => Some('\''),
            _ => None,
        },
        plain => Some(plain),
    }
}

fn parse_index_literal(text: &str) -> Option<usize> {
    let trimmed = text.trim().replace('_', "");
    if trimmed.is_empty() || !trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    trimmed.parse().ok()
}

// Shared bare-identifier predicate so the guard producer (`activation`)
// and the evaluator apply the same identifier rule.
pub(in crate::analysis) fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}
#[cfg(test)]
mod tests;
