//! #17980: an asserted expression that maps the old and the new returned
//! literal to one value cannot tell them apart.
//!
//! `expect(role("bo").length).toBe(4)` names the owner call, but `.length`
//! is 4 for `"user"` and for `"mate"`. When the changed line is the owner's
//! only `return` and returns a plain literal before and after, the asserted
//! projection of the owner call (`.length`, `[n]`, `.at(n)`,
//! `.includes(literal)`, and `===` / `!==` / `==` / `!=` against a literal)
//! is computed for both literals. A relational comparison compared with
//! `true` / `false` is not exact at all (rule 9b, #18871), so it never
//! reaches this module; an equality comparison keeps its exact grade there
//! and is read here (#19028). Equal results mean the assertion reads a value the change
//! does not move, as a read of a sibling field does (RIPR-SPEC-0243 rule 24).
//!
//! Everything this module cannot compute keeps the existing credit: a
//! returned expression that is not a plain literal, an owner with a second
//! `return`, a `return` inside a block, a nested function or class, a method
//! owner, an `async` or generator owner, any other projection, and a
//! projection whose base is not exactly one owner call.

use super::classifier::{observed_is_one_owner_call_spelling, ts_mask_literals_and_comments};
use super::{OwnerKind, TypeScriptOwner};

/// A value a plain literal or one of the read projections can be.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Str(String),
    /// The bits of a finite `f64`, with `-0` stored as `0`.
    Num(u64),
    Bool(bool),
    Null,
    Undefined,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Literal {
    Scalar(Value),
    Array(Vec<Value>),
}

/// The old and new literal of a changed `return <literal>;` line that is the
/// owner's only `return`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptChangedReturnLiteral {
    old: Literal,
    new: Literal,
}

#[derive(Clone, Debug, PartialEq)]
enum Projection {
    Length,
    /// `[n]` or `.at(n)`; a negative index counts from the end (`.at` only).
    Index(i64),
    Includes(Value),
    /// `=== literal` and its three siblings. Negation is not kept: it cannot
    /// make two equal results differ.
    Equals {
        literal: Value,
        loose: bool,
    },
}

/// The changed literal pair, when `new_line` and `old_line` are both
/// `return <plain literal>;` (closing `;` included) with different literals and the owner is a
/// function or arrow whose source holds exactly one `return`, directly in
/// its body (not inside a block or an object member), no nested function or
/// class, and no `async`, generator or `finally` form. `None` otherwise.
pub(crate) fn ts_changed_return_literal(
    owner: &TypeScriptOwner,
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedReturnLiteral> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let change = ts_changed_literal_of_return(old_line, new_line)?;
    let masked = ts_mask_literals_and_comments(owner.source_text.as_deref()?);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let words = |word: &str| {
        masked
            .split(|c: char| !is_word(c))
            .filter(|token| *token == word)
            .count()
    };
    let function_heads = words("function") + masked.matches("=>").count();
    // The `return` sits directly in the owner's body: one brace is open.
    // The keyword is found as a whole word, as it is counted, so a name
    // such as `returnValue` is not taken for it.
    let return_at = masked.match_indices("return").find_map(|(at, word)| {
        let before = masked.get(..at)?.chars().next_back();
        let after = masked.get(at + word.len()..)?.chars().next();
        (!before.is_some_and(is_word) && !after.is_some_and(is_word)).then_some(at)
    })?;
    let before_return = masked.get(..return_at)?;
    let open_braces = before_return.matches('{').count();
    let closed_braces = before_return.matches('}').count();
    (words("return") == 1
        && open_braces == closed_braces + 1
        && function_heads <= 1
        && words("async") == 0
        && words("yield") == 0
        && words("finally") == 0
        && words("class") == 0
        && !masked.contains("function*")
        && !masked.contains("function *"))
    .then_some(change)
}

/// The changed literal pair of one `return <plain literal>;` line, whatever
/// else the owner returns. Only a caller that already knows the call runs this
/// `return`, or that keeps its verdict on a pair, may read it.
pub(crate) fn ts_changed_literal_of_return(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedReturnLiteral> {
    let old = returned_literal(old_line?)?;
    let new = returned_literal(new_line)?;
    (old != new).then_some(TypeScriptChangedReturnLiteral { old, new })
}

impl TypeScriptChangedReturnLiteral {
    /// `true` when `observed` is one owner call under a projection this
    /// module computes, and the projection of the old literal equals the
    /// projection of the new one.
    pub(crate) fn hidden_by(
        &self,
        observed: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        self.projections_differ(observed, owner_names, owner_receivers) == Some(false)
    }

    /// `true` when `observed` is one owner call under a projection this
    /// module computes, and the projection of the old literal differs from
    /// the projection of the new one. The computed pair is the stronger
    /// reading, so a rule that lowers a projection by its kind alone
    /// (#18185: `.length`, `.includes(..)`) steps aside for it.
    pub(crate) fn separated_by(
        &self,
        observed: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        self.projections_differ(observed, owner_names, owner_receivers) == Some(true)
    }

    /// Whether the computed projection of the old literal differs from that
    /// of the new one; `None` when `observed` is not one owner call under a
    /// projection this module computes for both literals.
    fn projections_differ(
        &self,
        observed: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> Option<bool> {
        let (base, projection) =
            split_comparison(observed.trim()).or_else(|| split_projection(observed.trim()))?;
        if !owner_names
            .iter()
            .any(|name| observed_is_one_owner_call_spelling(base, name, owner_receivers))
        {
            return None;
        }
        let old = project(&self.old, &projection)?;
        let new = project(&self.new, &projection)?;
        Some(old != new)
    }
}

fn returned_literal(line: &str) -> Option<Literal> {
    let expression = line.trim().strip_prefix("return ")?.trim();
    // The closing `;` shows that the literal is the whole returned
    // expression: without it the next line may continue the expression
    // (`return ["a", "b"]` followed by `.slice(1);`).
    let expression = expression.strip_suffix(';')?.trim();
    if let Some(inner) = expression
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return array_elements(inner).map(Literal::Array);
    }
    scalar(expression).map(Literal::Scalar)
}

/// The elements of an array literal body: plain scalars separated by commas,
/// with an optional trailing comma. A hole, a spread or a nested value reads
/// `None`.
fn array_elements(inner: &str) -> Option<Vec<Value>> {
    let mut elements = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (offset, character) in inner.char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '"' | '\'') => quote = Some(character),
            None if character == ',' => {
                elements.push(scalar(inner.get(start..offset)?)?);
                start = offset + 1;
            }
            None => {}
        }
    }
    let last = inner.get(start..)?;
    if !last.trim().is_empty() {
        elements.push(scalar(last)?);
    }
    Some(elements)
}

/// A plain scalar literal: an ASCII quoted string without escapes, a finite
/// decimal number, `true`, `false`, `null` or `undefined`.
fn scalar(text: &str) -> Option<Value> {
    let text = text.trim();
    match text {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "null" => return Some(Value::Null),
        "undefined" => return Some(Value::Undefined),
        _ => {}
    }
    let mut characters = text.chars();
    if let (Some(open @ ('"' | '\'')), Some(close)) = (characters.next(), characters.next_back()) {
        let inner = characters.as_str();
        return (open == close && inner.is_ascii() && !inner.contains([open, '\\', '\n']))
            .then(|| Value::Str(inner.to_string()));
    }
    number(text).map(number_value)
}

fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    (digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.ends_with(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1)
        .then(|| text.parse::<f64>().ok())
        .flatten()
        .filter(|value| value.is_finite())
}

fn number_value(value: f64) -> Value {
    // `-0` and `0` are one value to every projection read here.
    Value::Num(if value.abs().to_bits() == 0 {
        0
    } else {
        value.to_bits()
    })
}

fn count_value(count: usize) -> Option<Value> {
    u32::try_from(count).ok().map(f64::from).map(number_value)
}

/// `observed` split into an operand and an equality with a plain literal, in
/// either order. Parentheses, `!(..)`, `Boolean(..)`, a one-element `[..]`,
/// `Promise.resolve(..)` and a further comparison with `true` / `false`
/// around the comparison are removed: each keeps two equal results equal.
fn split_comparison(observed: &str) -> Option<(&str, Projection)> {
    let mut text = observed;
    while let Some(inner) = [
        ("!(", ')'),
        ("Boolean(", ')'),
        ("Promise.resolve(", ')'),
        ("(", ')'),
        ("[", ']'),
    ]
    .iter()
    .find_map(|(open, close)| text.strip_prefix(open)?.strip_suffix(*close))
    {
        text = inner.trim();
    }
    // The longer spelling first: `!==` holds `!=`, and `===` holds `==`.
    let split = ["!==", "===", "!=", "=="].iter().find_map(|operator| {
        let loose = operator.len() == 2;
        let equals = |literal| Projection::Equals { literal, loose };
        let right = text
            .rsplit_once(operator)
            .and_then(|(base, value)| Some((base.trim(), equals(scalar(value)?))));
        right.or_else(|| {
            let (value, base) = text.split_once(operator)?;
            Some((base.trim(), equals(scalar(value)?)))
        })
    })?;
    // `(f(x) === 5) === false` compares the inner result again.
    if let (
        base,
        Projection::Equals {
            literal: Value::Bool(_),
            ..
        },
    ) = &split
        && let Some(inner) = split_comparison(base)
    {
        return Some(inner);
    }
    Some(split)
}

/// `observed` split into the expression a projection applies to and the
/// projection, when it ends in one this module computes.
fn split_projection(observed: &str) -> Option<(&str, Projection)> {
    if let Some(base) = observed.strip_suffix(".length") {
        return Some((base, Projection::Length));
    }
    if let Some(rest) = observed.strip_suffix(']') {
        let (base, index) = rest.rsplit_once('[')?;
        let index = index.trim();
        return (!index.is_empty() && index.chars().all(|c| c.is_ascii_digit()))
            .then(|| index.parse::<i64>().ok())
            .flatten()
            .map(|index| (base, Projection::Index(index)));
    }
    if let Some(rest) = observed.strip_suffix(')') {
        if let Some((base, index)) = rest.rsplit_once(".at(") {
            let index = index.trim();
            let digits = index.strip_prefix('-').unwrap_or(index);
            return (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
                .then(|| index.parse::<i64>().ok())
                .flatten()
                .map(|index| (base, Projection::Index(index)));
        }
        let (base, needle) = rest.rsplit_once(".includes(")?;
        return scalar(needle).map(|needle| (base, Projection::Includes(needle)));
    }
    None
}

fn project(literal: &Literal, projection: &Projection) -> Option<Value> {
    match (projection, literal) {
        (Projection::Length, Literal::Scalar(Value::Str(text))) => count_value(text.len()),
        (Projection::Length, Literal::Array(elements)) => count_value(elements.len()),
        (Projection::Index(index), Literal::Array(elements)) => Some(
            resolve_index(*index, elements.len())
                .and_then(|at| elements.get(at).cloned())
                .unwrap_or(Value::Undefined),
        ),
        (Projection::Index(index), Literal::Scalar(Value::Str(text))) => Some(
            resolve_index(*index, text.len())
                .and_then(|at| text.get(at..=at))
                .map_or(Value::Undefined, |unit| Value::Str(unit.to_string())),
        ),
        (Projection::Includes(needle), Literal::Array(elements)) => {
            Some(Value::Bool(elements.contains(needle)))
        }
        (Projection::Includes(Value::Str(needle)), Literal::Scalar(Value::Str(text))) => {
            Some(Value::Bool(text.contains(needle.as_str())))
        }
        (Projection::Equals { literal, loose }, Literal::Scalar(value)) => {
            // Loose equality across types coerces; that is not computed here.
            (!loose || std::mem::discriminant(value) == std::mem::discriminant(literal))
                .then(|| Value::Bool(value == literal))
        }
        _ => None,
    }
}

/// The element position `index` names in a sequence of `len` elements; a
/// negative index counts from the end. `None` when it is out of range.
fn resolve_index(index: i64, len: usize) -> Option<usize> {
    let len = i64::try_from(len).ok()?;
    let at = if index < 0 { len + index } else { index };
    (0..len)
        .contains(&at)
        .then(|| usize::try_from(at).ok())
        .flatten()
}
