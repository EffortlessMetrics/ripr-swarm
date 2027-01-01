//! RIPR-SPEC-0231 rule 1 for boolean-valued operands (#7598): a comparison,
//! disjunction or `matches!` that an assertion only reads through a boolean
//! literal, a negation or an operator the classifier does not read pins no
//! value, so it never earns an exact kind.

use super::arguments::{
    AssertionComparison, assertion_comparison, boolean_assertion_macro_condition,
    is_complete_macro_invocation, split_top_level_commas,
};
use super::patterns::{
    boolean_literal_value, contains_negated_pattern, has_top_level_disjunction,
    has_top_level_exact_equality, pattern_conjunct_assertions, pattern_invocation_spans,
    split_top_level_conjuncts, strip_not_call, top_level_comparison_operator, unwrap_parentheses,
};
use crate::analysis::extract::mask_comments_and_strings;

/// How an assertion that compares a boolean-valued operand with a boolean
/// literal reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BoolOperandReading {
    /// The assertion only states a relation, so it reads no stronger than
    /// the inequality ceiling: the operand is asserted false
    /// (`assert_eq!(r == Err(E::Bad), false)`), holds a deciding `||`, or
    /// compares with `!=`, `<`, `>`, `<=` or `>=`.
    Capped,
    /// The operand is an `&&` chain with a `matches!` conjunct and no pinning
    /// `==` conjunct asserted true, which reads like the same chain in
    /// `assert!` (rule 3): this assertion text.
    Chain(String),
    /// The operand is an `&&` chain with a pinning `==` conjunct and at
    /// least one conjunct that states only a relation
    /// (`a == b && !matches!(r, Err(E::Bad))`, `a == b && r != Err(E::Bad)`):
    /// the same equality assertion over the other conjuncts. The relation
    /// conjunct pins nothing, so it lends the reading no kind (rule 1;
    /// #7947). Only the equality-macro form produces it; condition macros
    /// (`assert!`, `ensure!`) read `None` here.
    Rest(String),
}

/// The reading of an equality macro with one boolean-literal operand
/// (`assert_eq!(X, true)`, `assert_ne!(false, X)` and the `debug_` and
/// `prop_` spellings), or a boolean assertion whose whole condition is such a
/// comparison (`ensure!((a == b) == false)`), when `X` is boolean-valued: an
/// `==`, `!=`, `<`, `>`, `<=` or `>=` comparison, an `||` or an `&&` at its
/// top level, through any `!` or `.not()`. `None` leaves the assertion to
/// the other rules: `X` is a bare value or call (`assert_eq!(is_valid(x),
/// true)` pins a bool result), a whole `matches!` (its polarity rule reads
/// it), or a comparison asserted true that may pin (`assert_eq!(a == b,
/// true)`).
pub(super) fn bool_literal_comparison_reading(line: &str) -> Option<BoolOperandReading> {
    if compares_test_with_non_literal(line) {
        return Some(BoolOperandReading::Capped);
    }
    let (operand, mut positive, in_condition, literal_side) = compared_with_bool_literal(line)?;
    // A value wrapper matched by one around the literal holds the operand
    // (`Some(matches!(..))` against `Some(true)`), so it is no call that
    // may discard a pattern. Against a bare literal the wrapper must
    // compare with a `bool` itself, so it stays an unread call
    // (`Wrapper(matches!(..))` against `true`; review of 5f6ffed).
    let mut operand = operand.trim();
    let mut literal_side = literal_side.trim();
    loop {
        if let Some(inner) = unwrapped_wrapper_argument(operand) {
            operand = unwrap_parentheses(inner.trim());
        } else if let Some(inner) = passthrough_receiver(operand) {
            operand = unwrap_parentheses(inner.trim());
        } else if let (Some((inner, shape)), Some((literal_inner, literal_shape))) = (
            shaped_wrapper_argument(operand),
            shaped_wrapper_argument(literal_side),
        ) && shape == literal_shape
        {
            operand = unwrap_parentheses(inner.trim());
            literal_side = unwrap_parentheses(literal_inner.trim());
        } else {
            break;
        }
    }
    // An operand that feeds a `matches!` to an unread call or operator, in
    // any conjunct, may invert it (`assert_eq!(f(matches!(r, Ok(3))), true)`).
    // The whole operand caps: unlike a boolean assertion, no conjunct drops.
    let operand_assertion = format!("assert!({operand}\n);");
    if contains_unread_pattern_operand(&operand_assertion)
        || unread_pattern_conjunct_rest(&operand_assertion).is_some()
    {
        return Some(BoolOperandReading::Capped);
    }
    let (core, negated, literal_compared) = strip_negations(operand.trim());
    if negated {
        positive = !positive;
    }
    // A whole `matches!` asserted false through a peeled spelling
    // (`assert_eq!(matches!(..).eq(&true), false)`) excludes the pattern;
    // the polarity rule sees only `matches!(..)` compared directly.
    if !positive && is_whole_pattern(core) {
        return Some(BoolOperandReading::Capped);
    }
    // A single `&` requires both sides like `&&`, so the operand reads as
    // the same `&&` chain.
    let conjoined = conjoin_single_ampersands(core);
    let core = conjoined.as_str();
    let disjunction = has_top_level_disjunction(core);
    let conjunction = split_top_level_conjuncts(core).len() > 1;
    let comparison =
        top_level_comparison_operator(core).and_then(|(at, width)| core.get(at..at + width));
    let relational = has_top_level_relational_operator(core);
    // `^` and `|` bind tighter than a comparison, so they decide only
    // an operand with no top-level comparison, and may invert or discard a
    // pattern or comparison inside it (`matches!(r, Ok(3)) ^ flag`,
    // `(r == Err(E::Bad)) ^ true`). Over plain bool values
    // (`is_a(x) ^ true`) they still pin a bool result.
    let holds_test = {
        let masked = mask_comments_and_strings(core);
        masked.contains("matches!")
            || masked.contains("==")
            || masked.contains("!=")
            || holds_comparison_call(&masked)
    };
    let bitwise =
        comparison.is_none() && !relational && holds_test && has_top_level_bitwise_operator(core);
    if !(disjunction || conjunction || comparison.is_some() || relational || bitwise) {
        // A comparison spelled as a method call (`r.eq(&Err(E::Bad))`,
        // `score(2).ne(&0)`) reads like its operator: only `eq` asserted
        // true may pin (#7931).
        return method_comparison(core)
            .filter(|method| *method != "eq" || !positive)
            .map(|_| BoolOperandReading::Capped);
    }
    if !positive || disjunction || bitwise {
        return Some(BoolOperandReading::Capped);
    }
    if conjunction {
        // A whole condition compared with `true` is already capped by the
        // compared-pattern rule, so only the equality-macro form is read
        // as its chain here; the chain never raises that cap.
        if in_condition {
            return None;
        }
        let conjuncts = split_top_level_conjuncts(core);
        if conjuncts.iter().any(|conjunct| {
            has_top_level_exact_equality(conjunct) && !conjunct_states_relation(conjunct)
        }) {
            let rest: Vec<&str> = conjuncts
                .iter()
                .filter(|conjunct| !conjunct_states_relation(conjunct))
                .map(|conjunct| conjunct.trim())
                .collect();
            if rest.len() == conjuncts.len() {
                return None;
            }
            // The rest keeps the equality-macro form, so `a == b` reads as
            // `assert_eq!(a == b, true)` does.
            return Some(BoolOperandReading::Rest(format!(
                "assert_eq!({}\n, true\n);",
                rest.join("\n && ")
            )));
        }
        // With no pinning `==` conjunct, a negated, `!=`, relational or
        // false-compared conjunct states only a relation
        // (`score(2) != 0 && flag`, `flag && !matches!(r, Err(E::Bad))`).
        if conjuncts
            .iter()
            .any(|conjunct| conjunct_states_relation(conjunct))
        {
            return Some(BoolOperandReading::Capped);
        }
        let chain = format!("assert!({core}\n);");
        pattern_conjunct_assertions(&chain)?;
        // A chain compared with a literal inside the operand
        // (`(ready && matches!(r, Ok(3))) == true`) keeps the
        // compared-pattern cap, as in a whole condition.
        return Some(if literal_compared {
            BoolOperandReading::Capped
        } else {
            BoolOperandReading::Chain(chain)
        });
    }
    (comparison == Some("!=") || relational).then_some(BoolOperandReading::Capped)
}

/// `text` through any leading `!`, trailing `.not()` or comparison with a
/// boolean literal (`X == false`, `X != true`, `X == true`), and whether
/// an odd number of negations applied. `!` binds tighter than a binary
/// operator, so it negates the whole only when the rest is one operand
/// (`!(a && b)`, not `!flag && b`). The third value says whether a literal
/// comparison was peeled.
fn strip_negations(text: &str) -> (&str, bool, bool) {
    let mut core = unwrap_parentheses(text);
    let mut negated = false;
    let mut literal_compared = false;
    loop {
        if let Some(rest) = core.strip_prefix('!') {
            let rest = rest.trim();
            let inner = unwrap_parentheses(rest);
            if inner.len() == rest.len() && !is_single_operand(rest) {
                break;
            }
            core = inner;
        } else if let Some(receiver) = strip_not_call(core).or_else(|| not_path_call_operand(core))
        {
            core = unwrap_parentheses(receiver.trim());
        } else if let Some(inner) = unwrap_block(core) {
            // A block around one expression is that expression
            // (`{ r == Err(E::Bad) }`).
            core = unwrap_parentheses(inner);
            continue;
        } else if let Some(inner) = bool_preserving_operand(core) {
            core = inner;
            continue;
        } else if let Some((operand, flips)) =
            literal_compared_operand(core).or_else(|| method_literal_operand(core))
        {
            core = operand;
            literal_compared = true;
            if !flips {
                continue;
            }
        } else {
            break;
        }
        negated = !negated;
    }
    (core, negated, literal_compared)
}

/// The one argument of a path call to `not` (`Not::not(x)`,
/// `std::ops::Not::not(x)`, `<bool as Not>::not(x)`, `bool::not(x)`;
/// #8101), which negates it like `!x` and `x.not()` do. Any path counts:
/// a function named `not` most likely inverts, and reading it as a
/// negation only lowers a reading (review of 1ae0c07).
fn not_path_call_operand(text: &str) -> Option<&str> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    let open = masked.find('(')?;
    let head = masked.get(..open)?.trim_end().strip_suffix("not")?;
    head.trim_end().strip_suffix("::")?;
    if !is_path_head(head) {
        return None;
    }
    let argument = super::arguments::parenthesized_contents(text.get(open..)?.trim_end())?;
    let commas = super::arguments::split_top_level_commas(argument);
    (commas.len() == 1).then_some(argument)
}

/// The operand of a top-level `==` or `!=` whose other side is a boolean
/// literal, and whether the comparison negates it (`X == false`).
fn literal_compared_operand(text: &str) -> Option<(&str, bool)> {
    // `==` binds tighter than `&&` and `||`: in `a && x == false` the
    // literal compares only `x`.
    if split_top_level_conjuncts(text).len() > 1 || has_top_level_disjunction(text) {
        return None;
    }
    let (at, width) = top_level_comparison_operator(text)?;
    let not_equal = text.get(at..at + width)? == "!=";
    let (left, right) = (text.get(..at)?, text.get(at + width..)?);
    let literal = |side: &str| literal_spelling_value(&mask_comments_and_strings(side));
    let (operand, value) = match (literal(left), literal(right)) {
        (None, Some(value)) => (left, value),
        (Some(value), None) => (right, value),
        _ => return None,
    };
    Some((unwrap_parentheses(operand.trim()), value == not_equal))
}

/// The value of a boolean literal through the spellings that keep it: a
/// reference, a one-expression block, a `bool` cast or `bool::from`, each
/// through grouping parentheses (`&false`, `{ false }`, `(false as bool)`,
/// `bool::from(false)`; #7931), and through a `!` that negates it
/// (`!&true`; #7993). `side` is masked.
fn literal_spelling_value(side: &str) -> Option<bool> {
    let mut text = side.trim();
    let mut negated = false;
    loop {
        text = unwrap_parentheses(text);
        if let Some(value) = boolean_literal_value(text) {
            return Some(value != negated);
        }
        if let Some(rest) = text.strip_prefix('!') {
            negated = !negated;
            text = rest.trim();
            continue;
        }
        let cast = text.strip_suffix("bool").and_then(|rest| {
            rest.trim_end()
                .strip_suffix("as")
                .filter(|head| head.ends_with(char::is_whitespace))
        });
        let from = text
            .strip_prefix("bool::from")
            .and_then(|rest| super::arguments::parenthesized_contents(rest.trim_start()));
        text = text
            .strip_prefix('&')
            .or(cast)
            .or(from)
            .or_else(|| unwrap_block(text))
            .or_else(|| value_wrapper_argument(text))?
            .trim();
    }
}

/// The expression inside a block that holds only that expression
/// (`{ r == Err(E::Bad) }`): the first `{` closes at the last `}` and no
/// top-level `;` ends a statement before it.
pub(super) fn unwrap_block(text: &str) -> Option<&str> {
    let text = text.trim();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let masked = mask_comments_and_strings(inner);
    let mut depth = 0usize;
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b';' if depth == 0 => return None,
            _ => {}
        }
    }
    let trimmed = inner.trim();
    (depth == 0 && !trimmed.is_empty()).then_some(trimmed)
}

/// The comparison method (`eq`, `ne`, `lt`, `le`, `gt` or `ge`) when `text`
/// is one call to it (`r.eq(&Err(E::Bad))`, `PartialEq::eq(&r, &x)`; #7931).
fn method_comparison(text: &str) -> Option<&'static str> {
    comparison_call(text).map(|(name, _, _)| name)
}

/// A comparison spelled as one call: its method name and its two sides,
/// either a receiver and an argument (`score(2).ne(&0)`) or the two
/// arguments of a path call (`PartialEq::eq(&r, &x)`,
/// `<_ as PartialEq>::eq(&r, &x)`). A method call binds tighter than any
/// operator, so the receiver must be one operand (`flag && r.eq(&x)` calls
/// `eq` on `r` only) and the path call must be the whole text.
fn comparison_call(text: &str) -> Option<(&'static str, &str, &str)> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    // A trailing comment is masked to spaces; the call ends at its `)`.
    let masked = masked.trim_end();
    if !masked.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in masked.bytes().enumerate().rev() {
        match byte {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    let head = masked.get(..open)?.trim_end();
    let arguments = text.get(open + 1..masked.len() - 1)?;
    const NAMES: [&str; 6] = ["eq", "ne", "lt", "le", "gt", "ge"];
    for name in NAMES {
        let Some(rest) = head.strip_suffix(name) else {
            continue;
        };
        if let Some(receiver) = rest.trim_end().strip_suffix('.') {
            let receiver = text.get(..receiver.len())?.trim();
            // A leading unary operator applies to the call's result
            // (`!x.eq(&y)` is `!(x.eq(&y))`), so it is not the receiver.
            let unary = receiver.starts_with(['!', '&', '*', '-']);
            if !receiver.is_empty() && !unary && is_single_operand(receiver) {
                return Some((name, receiver, arguments.trim()));
            }
        }
        if is_path_head(rest) {
            return split_two_arguments(arguments).map(|(left, right)| (name, left, right));
        }
    }
    None
}

/// Whether masked `head` is the whole path before an associated function
/// name: segments joined by `::`, through a qualified-self head or
/// generics (`PartialEq::`, `Result::`, `<_ as PartialEq>::`,
/// `<Result<u8, E> as PartialEq>::`; #7993). Any path's two-argument
/// `eq` reads like `PartialEq::eq`: a cap only lowers a reading, and `eq`
/// asserted true still pins. An operator outside the angles, or a space
/// there that does not sit beside a `::` separator (`flag && PartialEq::`,
/// `a < b`, `x Result::`), ends the path, so the call is not the whole
/// text; `Result :: eq` keeps it. Inside the angles a const-generic block
/// is one argument, and an unbalanced block, or a `{`, `}` or `;` outside
/// one, rejects the head (#8081).
fn is_path_head(head: &str) -> bool {
    let head = head.trim_end();
    if !head.ends_with("::") {
        return false;
    }
    let bytes = head.as_bytes();
    // Unformatted code may space a separator (`Result :: eq`); a space
    // anywhere else outside the angles ends the path.
    let beside_separator = |index: usize| {
        let before = bytes
            .get(..index)
            .and_then(|head| head.iter().rev().find(|byte| !byte.is_ascii_whitespace()));
        let after = bytes
            .get(index..)
            .and_then(|tail| tail.iter().find(|byte| !byte.is_ascii_whitespace()));
        before == Some(&b':') || after == Some(&b':')
    };
    let mut generics = 0usize;
    // A const-generic block inside the angles (`C::<{ A > B }>::ne`) is one
    // argument: its `<`, `>` and spaces are not the path's.
    let mut blocks = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b';' => return false,
            b'{' if generics > 0 => blocks += 1,
            b'}' if blocks > 0 => blocks -= 1,
            _ if blocks > 0 => {}
            b'<' if generics > 0
                || index == 0
                || (index >= 2 && bytes.get(index - 2..index) == Some(&b"::"[..])) =>
            {
                generics += 1;
            }
            b'>' if generics > 0 && (index == 0 || bytes.get(index - 1) != Some(&b'-')) => {
                generics -= 1;
            }
            b'{' | b'}' => return false,
            _ if generics > 0 => {}
            b':' | b'_' => {}
            _ if (byte.is_ascii_alphanumeric() || !byte.is_ascii()) => {}
            _ if byte.is_ascii_whitespace() && beside_separator(index) => {}
            _ => return false,
        }
    }
    generics == 0 && blocks == 0
}

/// The two arguments of a call's argument list when it holds exactly two,
/// allowing a trailing comma (`PartialEq::eq(&r, &x,)`). Commas inside
/// brackets or turbofish generics (`::<K, V>`) do not separate arguments.
fn split_two_arguments(arguments: &str) -> Option<(&str, &str)> {
    let masked = mask_comments_and_strings(arguments);
    let trimmed = masked.trim_end();
    let end = trimmed.strip_suffix(',').map_or(trimmed.len(), str::len);
    let arguments = arguments.get(..end)?;
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut generics = 0usize;
    let mut comma = None;
    for (index, &byte) in bytes.iter().enumerate().take(end) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            // Inside a turbofish every `<` opens a nested generic
            // (`::<Vec<u8>, u8>`).
            b'<' if depth == 0
                && (generics > 0
                    || (index >= 2 && bytes.get(index - 2..index) == Some(&b"::"[..]))) =>
            {
                generics += 1;
            }
            // `->` inside generics (`Fn() -> T`) closes nothing.
            b'>' if depth == 0
                && generics > 0
                && (index == 0 || bytes.get(index - 1) != Some(&b'-')) =>
            {
                generics -= 1;
            }
            b',' if depth == 0 && generics == 0 => {
                if comma.is_some() {
                    return None;
                }
                comma = Some(index);
            }
            _ => {}
        }
    }
    let comma = comma?;
    let (left, right) = (
        arguments.get(..comma)?.trim(),
        arguments.get(comma + 1..)?.trim(),
    );
    (!left.is_empty() && !right.is_empty()).then_some((left, right))
}

/// The operand of an `eq` or `ne` call whose other side is a boolean
/// literal, and whether the call negates it (`x.eq(&false)`; #7931).
fn method_literal_operand(text: &str) -> Option<(&str, bool)> {
    let (name, left, right) = comparison_call(text)?;
    if !matches!(name, "eq" | "ne") {
        return None;
    }
    let literal = |side: &str| literal_spelling_value(&mask_comments_and_strings(side));
    let (operand, value) = match (literal(left), literal(right)) {
        (None, Some(value)) => (left, value),
        (Some(value), None) => (right, value),
        _ => return None,
    };
    Some((unwrap_parentheses(operand), value == (name == "ne")))
}

/// The operand inside a spelling that keeps its bool value: a reference to
/// a single operand, `bool::from(..)` or a single operand cast `as bool`
/// (`&(r == Err(E::Bad))`, `(r == Err(E::Bad)) as bool`; #7931), or that
/// carries it as an integer: a cast to an integer type or `u8::from(..)`
/// (`(r == Err(E::Bad)) as u8`; #8093). A cast keeps whether its operand
/// is a test, so a test compared through one is read like the test; an
/// integer is no boolean literal, so `0` and `1` on the other side never
/// pin it.
fn bool_preserving_operand(text: &str) -> Option<&str> {
    let text = text.trim();
    let single = |operand: &str| {
        let operand = operand.trim();
        unwrap_parentheses(operand).len() < operand.len() || is_single_operand(operand)
    };
    if let Some(rest) = text.strip_prefix('&').filter(|rest| single(rest)) {
        return Some(unwrap_parentheses(rest.trim()));
    }
    if let Some(inner) = BOOL_CARRYING_TYPES.iter().find_map(|ty| {
        text.strip_prefix(ty)?
            .trim_start()
            .strip_prefix("::")?
            .trim_start()
            .strip_prefix("from")
            .and_then(|rest| super::arguments::parenthesized_contents(rest.trim_start()))
    }) {
        return Some(unwrap_parentheses(inner.trim()));
    }
    if let Some(inner) = conversion_call_argument(text) {
        return Some(unwrap_parentheses(inner.trim()));
    }
    if let Some(inner) = value_wrapper_argument(text).or_else(|| passthrough_receiver(text)) {
        return Some(unwrap_parentheses(inner.trim()));
    }
    let masked = mask_comments_and_strings(text);
    let head = BOOL_CARRYING_TYPES.iter().find_map(|ty| {
        let head = masked.strip_suffix(ty)?.trim_end().strip_suffix("as")?;
        head.ends_with(char::is_whitespace).then_some(head)
    })?;
    let operand = text.get(..head.len())?;
    single(operand).then(|| unwrap_parentheses(operand.trim()))
}

/// The one argument of a conversion spelled through the `From` or `Into`
/// trait (`From::from(x)`, `<u8 as From<bool>>::from(x)`,
/// `Into::<u8>::into(x)`, `std::primitive::u8::from(x)`; #8101). A
/// conversion of a `bool` keeps whether it is a test.
fn conversion_call_argument(text: &str) -> Option<&str> {
    let masked = mask_comments_and_strings(text);
    // The call's own argument list closes the text; an earlier parenthesis
    // may sit inside the path (`<u8 as From<(bool)>>::from(x)`).
    let open = final_group_open(masked.trim_end())?;
    let callee = masked.get(..open)?.trim_end();
    let head = callee
        .strip_suffix("from")
        .or_else(|| callee.strip_suffix("into"))?;
    let path = head.trim_end().strip_suffix("::")?;
    let names_conversion = path.contains("From")
        || path.contains("Into")
        || BOOL_CARRYING_TYPES.iter().any(|ty| {
            let path = path.trim_end();
            path == *ty
                || path
                    .strip_suffix(ty)
                    .is_some_and(|rest| rest.ends_with("::"))
        });
    if !names_conversion || !is_path_head(head) {
        return None;
    }
    let argument = super::arguments::parenthesized_contents(text.get(open..)?.trim_end())?;
    (super::arguments::split_top_level_commas(argument).len() == 1).then_some(argument)
}

/// The one element of a value wrapper around `text`'s whole expression: a
/// constructor call (`Some(x)`, `Ok(x)`, `Wrapper(x)`, `E::V(x)`), a
/// `new` or `from` path call (`Box::new(x)`, `Wrapper::from(x)`), a
/// one-element array (`[x]`) or `vec![x]` (#8101). Comparing two such
/// wrappers compares what they hold, so a test inside one is still a test,
/// and a boolean literal inside one is still that literal
/// (`Some(r == Err(E::Bad))` against `Some(expected)` or `Some(true)`).
/// Reading an unknown constructor as a wrapper only lowers a reading.
fn value_wrapper_argument(text: &str) -> Option<&str> {
    wrapper_contents(text).and_then(single_element)
}

/// What a value wrapper around `text` holds, however many elements:
/// the contents of an array or `vec!` literal, or the arguments of a
/// constructor call (`Wrapper(..)`, `Foo::new(..)`).
fn wrapper_contents(text: &str) -> Option<&str> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    let masked = masked.as_str();
    let list = masked.strip_prefix("vec!").map_or(masked, str::trim_start);
    if list.starts_with('[') {
        let whole = super::arguments::delimited_contents_at(list, 0)
            .is_some_and(|contents| contents.len() + 2 == list.len());
        let open = masked.len() - list.len();
        return whole.then(|| text.get(open + 1..text.len() - 1)).flatten();
    }
    let open = final_group_open(masked)?;
    let callee = masked.get(..open)?.trim_end();
    let callee = without_turbofish(callee).map_or(callee, str::trim_end);
    let path = callee.trim_end_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
    let name = callee.get(path.len()..)?;
    let constructor = name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && (path.is_empty() || is_path_head(path));
    let associated = matches!(name, "new" | "from") && is_path_head(path);
    if !(constructor || associated) {
        return None;
    }
    text.get(open + 1..text.len() - 1)
}

/// `text` without leading references (`&`, `&mut`) and grouping parentheses
/// that hold one value: neither changes which value is compared (#8654). A
/// tuple's parentheses stay.
fn peel_references_and_groups(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        if let Some(rest) = text.strip_prefix('&') {
            // `mut` is a keyword only when no name character follows it
            // (`&mut(..)`, `&mut\nx`, but not `&mutable`).
            let rest = rest.trim_start();
            let after_mut = rest.strip_prefix("mut").filter(|after| {
                !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
            });
            text = after_mut.unwrap_or(rest).trim_start();
        } else if let Some(inner) = grouped_value(text) {
            text = inner.trim();
        } else {
            return text;
        }
    }
}

/// The value inside `text` when it is one parenthesized group with no
/// top-level comma (not a tuple).
fn grouped_value(text: &str) -> Option<&str> {
    let contents = whole_group_contents(text)?;
    // A trailing comma makes a one-element tuple, even before a comment
    // (`(x == 1, /* note */)`).
    let single = split_top_level_commas(contents)
        .iter()
        .filter(|element| !element.trim().is_empty())
        .nth(1)
        .is_none()
        && !mask_comments_and_strings(contents)
            .trim_end()
            .ends_with(',');
    single.then_some(contents)
}

/// The contents of a bare tuple (`(x == 1, y)`, `(x == 1,)`), which holds its
/// elements like a wrapper does.
fn tuple_contents(text: &str) -> Option<&str> {
    let contents = whole_group_contents(text)?;
    grouped_value(text).is_none().then_some(contents)
}

/// The contents of `text` when it is one parenthesized group.
fn whole_group_contents(text: &str) -> Option<&str> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    let whole = masked.starts_with('(')
        && super::arguments::delimited_contents_at(text, 0)
            .is_some_and(|contents| contents.len() + 2 == text.len());
    whole.then(|| text.get(1..text.len() - 1)).flatten()
}

/// Whether `side` is a value wrapper, a struct literal, or a passthrough
/// method on one, that holds a test anywhere among its elements
/// (`Wrapper(r == Err(E::Bad))`, `Foo { ok: x == 1 }`,
/// `[matches!(r, Ok(3)); n]`, `vec![r == Err(E::Bad), x == 1]`). Unless the
/// other side wraps `true` the same way, the wrapper's equality does not
/// say the test held (reviews of ed1a892ca and #8615).
fn holds_wrapped_test(side: &str) -> bool {
    let side = peel_references_and_groups(side);
    if let Some(receiver) = passthrough_receiver(side) {
        return holds_wrapped_test(receiver);
    }
    let (contents, record) = match wrapper_contents(side) {
        Some(contents) => (contents, false),
        None => match record_contents(side) {
            Some(contents) => (contents, true),
            None => match tuple_contents(side) {
                Some(contents) => (contents, false),
                None => return false,
            },
        },
    };
    split_top_level_commas(contents).iter().any(|element| {
        let element = element.trim();
        let masked = mask_comments_and_strings(element);
        let value = top_level_semicolon(&masked)
            .and_then(|at| element.get(..at))
            .unwrap_or(element);
        let value = if record { field_value(value) } else { value };
        let value = block_tail(value);
        // A closure holds its body unevaluated: the test inside it is not
        // the value compared (`Foo::new(|v| v == 1)`; #8654).
        !is_closure(value) && (is_bool_test(value) || holds_wrapped_test(value))
    })
}

/// Whether `side` is a constructor or `new` call whose arguments are all
/// closures: the closures' tests are never evaluated into the value
/// (`Foo::new(|v| v == 1)`; #8654).
fn holds_only_closures(side: &str) -> bool {
    wrapper_contents(peel_references_and_groups(side)).is_some_and(|contents| {
        let elements = split_top_level_commas(contents);
        let mut present = elements.iter().filter(|element| !element.trim().is_empty());
        present.clone().next().is_some() && present.all(|element| is_closure(element))
    })
}

/// Whether `text` is a closure expression (`|v| ..`, `|| ..`, `move |v| ..`).
fn is_closure(text: &str) -> bool {
    let text = text.trim_start();
    let text = text
        .strip_prefix("move")
        .filter(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('|'))
        .unwrap_or(text);
    text.trim_start().starts_with('|')
}

/// Whether `side` reads a field or calls a method (other than a
/// passthrough) on a wrapper or struct literal that holds a test
/// (`Wrapper(x == 1).0`, `Some(x == 3).unwrap_or(false)`). The result need
/// not be the test: a method may invert it, and a field may hold another
/// element. A plain field read compared with `true` still pins the held
/// test (#8615) unless the wrapper holds other elements, one of which the
/// read may select instead.
fn holds_member_test(side: &str, other_is_true: bool) -> bool {
    let mut text = peel_references_and_groups(side);
    let mut called = false;
    let mut accessed = false;
    loop {
        if let Some(receiver) = passthrough_receiver(text) {
            text = peel_references_and_groups(receiver);
        } else if let Some((receiver, call)) = member_receiver(text) {
            (text, called, accessed) = (peel_references_and_groups(receiver), called || call, true);
        } else {
            break;
        }
    }
    accessed && holds_wrapped_test(text) && (called || !other_is_true || holds_other_elements(text))
}

/// Whether `text`, a wrapper or struct literal, holds more than one
/// element, so a field read need not select the test it carries
/// (`Foo { ok: x == 1, other: true }.other`).
fn holds_other_elements(text: &str) -> bool {
    let text = peel_references_and_groups(text);
    let contents = wrapper_contents(text)
        .or_else(|| record_contents(text))
        .or_else(|| tuple_contents(text));
    // A comment after a trailing comma is no element (`(x == 1, /* note */)`).
    contents.is_some_and(|contents| {
        split_top_level_commas(contents)
            .iter()
            .filter(|element| !mask_comments_and_strings(element).trim().is_empty())
            .nth(1)
            .is_some()
    })
}

/// The receiver of a trailing `.field`, `.0` or `.method(..)` access, and
/// whether it is a call.
fn member_receiver(text: &str) -> Option<(&str, bool)> {
    let masked = mask_comments_and_strings(text);
    let masked = masked.trim_end();
    if let Some(receiver) = index_receiver(masked) {
        return text.get(..receiver.len()).map(|receiver| (receiver, false));
    }
    let call = masked.ends_with(')');
    let callee = if call {
        let open = final_group_open(masked)?;
        let callee = masked.get(..open)?.trim_end();
        without_turbofish(callee).map_or(callee, str::trim_end)
    } else {
        masked
    };
    let (receiver, member) = callee.rsplit_once('.')?;
    let receiver = receiver.trim_end();
    let member = member.trim();
    let is_member = !member.is_empty()
        && member
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    // `1.5` is a float, and `a..b` a range.
    // A chain (`X.0.0`) ends its receiver in a name or digit.
    let after_value = receiver.ends_with([')', ']', '}']) || call || receiver.contains('.');
    (is_member && after_value && !receiver.is_empty() && !receiver.ends_with('.'))
        .then(|| text.get(..receiver.len()).map(|receiver| (receiver, call)))?
}

/// The receiver of a trailing `[index]` read (`vec![x == 1, y][0]`), which
/// selects one element, like a field. A bare array or `vec!` literal is not a
/// read.
fn index_receiver(masked: &str) -> Option<&str> {
    if !masked.ends_with(']') {
        return None;
    }
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    for index in (0..bytes.len()).rev() {
        match bytes.get(index) {
            Some(b')' | b']' | b'}') => depth += 1,
            Some(b'(' | b'[' | b'{') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let receiver = masked.get(..index)?.trim_end();
                    let reads_a_value = receiver.ends_with(|ch: char| {
                        crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ')' | ']' | '}')
                    });
                    return (bytes.get(index) == Some(&b'[') && reads_a_value).then_some(receiver);
                }
            }
            _ => {}
        }
    }
    None
}

/// The contents of a struct literal (`Foo { ok: x == 1 }`): braces after
/// a path whose last segment is capitalized, not a block after `if` or
/// `match`.
fn record_contents(text: &str) -> Option<&str> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    if !masked.ends_with('}') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in masked.bytes().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    let head = masked.get(..open)?.trim_end();
    let head = without_turbofish(head).map_or(head, str::trim_end);
    let path = head.trim_end_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
    let name = head.get(path.len()..)?;
    let capitalized = name.starts_with(|ch: char| ch.is_ascii_uppercase());
    (capitalized && (path.is_empty() || is_path_head(path)))
        .then(|| text.get(open + 1..text.len() - 1))?
}

/// The value of a struct literal's `field: value` element (`x == 1` in
/// `ok: x == 1`); a shorthand field or `..base` is its own value.
fn field_value(element: &str) -> &str {
    let masked = mask_comments_and_strings(element);
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b':' if depth == 0 => {
                let separator = bytes.get(index + 1) == Some(&b':')
                    || index.checked_sub(1).and_then(|before| bytes.get(before)) == Some(&b':');
                let name = masked.get(..index).map(str::trim);
                if !separator
                    && name.is_some_and(|name| {
                        !name.is_empty()
                            && name
                                .chars()
                                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                    })
                {
                    return element.get(index + 1..).unwrap_or(element).trim();
                }
                return element;
            }
            _ => {}
        }
    }
    element
}

/// The value a statement block ends in (`a == b` in `{ let a = 1; a == b }`);
/// any other text is its own value.
///
/// Each level of `{ .. }` is unwrapped in a loop, and only
/// [`BLOCK_TAIL_LEVELS`] of them: this reader runs on files the syntax-tree
/// parse refused for nesting, and as a recursion it overflowed the worker
/// stack on an operand of 100,000 nested blocks and aborted the run
/// (#20412). Each level also masks the text again, so the bound keeps the
/// work linear in the operand. A block nested past it is its own value, like
/// any text that is not a block: the callers that unwrap until nothing
/// changes then stop at once.
fn block_tail(value: &str) -> &str {
    let whole_value = value.trim();
    let mut value = whole_value;
    for _ in 0..=BLOCK_TAIL_LEVELS {
        let masked = mask_comments_and_strings(value);
        let whole = masked.starts_with('{')
            && super::arguments::delimited_contents_at(value, 0)
                .is_some_and(|contents| contents.len() + 2 == value.len());
        let Some(inner) = whole.then(|| value.get(1..value.len() - 1)).flatten() else {
            return value;
        };
        let inner_masked = mask_comments_and_strings(inner);
        let mut depth = 0usize;
        let mut start = 0;
        for (index, byte) in inner_masked.bytes().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => start = index + 1,
                _ => {}
            }
        }
        value = inner.get(start..).unwrap_or_default().trim();
    }
    whole_value
}

/// Nested statement blocks [`block_tail`] unwraps: the same count as the Rust
/// nesting budget, past which no syntax-tree reader sees the text either.
const BLOCK_TAIL_LEVELS: usize = 256;

/// The receiver of a method that returns what it holds (`.unwrap()`,
/// `.expect(..)`, `.clone()`, `.to_owned()`; #8101), when the receiver is
/// one operand: `Some(r == Err(E::Bad)).unwrap()` still carries the test.
fn passthrough_receiver(text: &str) -> Option<&str> {
    let masked = mask_comments_and_strings(text);
    let open = final_group_open(&masked)?;
    let callee = masked.get(..open)?.trim_end();
    let arguments = text.trim_end().get(open + 1..)?.strip_suffix(')')?;
    let receiver = match callee.rsplit_once('.')? {
        (receiver, "unwrap" | "clone" | "to_owned") if arguments.trim().is_empty() => receiver,
        (receiver, "expect") if split_top_level_commas(arguments).len() == 1 => receiver,
        _ => return None,
    };
    let receiver = text.get(..receiver.trim_end().len())?;
    is_single_operand(receiver).then_some(receiver)
}

/// The argument of a value wrapper opened by `.unwrap()` or `.expect(..)`
/// (`Some(matches!(..)).unwrap()`), which returns what the wrapper holds.
fn unwrapped_wrapper_argument(text: &str) -> Option<&str> {
    let receiver = passthrough_receiver(text)?;
    let method = mask_comments_and_strings(text.get(receiver.len()..)?);
    let method = method.trim_start();
    if !(method.starts_with(".unwrap") || method.starts_with(".expect")) {
        return None;
    }
    // Only the standard wrappers' `unwrap` is known to return what they
    // hold (review of 6b1c3c4).
    let callee = mask_comments_and_strings(receiver);
    let callee = callee.trim_start();
    let path = callee.get(..final_group_open(callee)?)?;
    let path = strip_path_generics(path.trim());
    // A longer path is standard only under `std::` or `core::`
    // (`custom::Option::Some` may unwrap to something else).
    let path = path.trim_start_matches("::");
    let path = path
        .strip_prefix("std::")
        .or_else(|| path.strip_prefix("core::"))
        .unwrap_or(path);
    let standard = matches!(
        path.split("::").map(str::trim).collect::<Vec<_>>()[..],
        ["Some"]
            | ["Option", "Some"]
            | ["option", "Option", "Some"]
            | ["Ok"]
            | ["Result", "Ok"]
            | ["result", "Result", "Ok"]
    );
    if !standard {
        return None;
    }
    value_wrapper_argument(receiver)
}

/// The value a wrapper around `text` holds, with the wrapper's own text
/// around it (whitespace dropped and the value replaced by `_`), so two
/// sides can be checked for the same wrapper (`Some(_)`, `[_;2]`). A
/// `new` or `from` call other than `Box`, `Rc` or `Arc` may discard its
/// argument, so it is no such wrapper (review of 6b1c3c4).
fn shaped_wrapper_argument(text: &str) -> Option<(&str, String)> {
    let inner = value_wrapper_argument(text)?;
    let start = (inner.as_ptr() as usize).checked_sub(text.as_ptr() as usize)?;
    let before = mask_comments_and_strings(text.get(..start)?);
    let after = mask_comments_and_strings(text.get(start + inner.len()..)?);
    let squeeze = |part: &str| {
        part.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
    };
    // A turbofish names the wrapper's type, not another wrapper
    // (`Ok::<bool, ()>(_)` or `Box::<bool>::new(_)` against the plain
    // spelling), and `Option::Some` is `Some`.
    let head = strip_path_generics(&squeeze(&before));
    let head = head.trim_start_matches("::");
    let mut head = head.to_string();
    // The standard wrappers spelled out in full are the same wrapper
    // (`std::option::Option::Some`, `core::result::Result::Ok`; #8654).
    for (from, to) in [
        ("std::option::Option::Some", "Some"),
        ("core::option::Option::Some", "Some"),
        ("option::Option::Some", "Some"),
        ("Option::Some", "Some"),
        ("std::result::Result::Ok", "Ok"),
        ("core::result::Result::Ok", "Ok"),
        ("result::Result::Ok", "Ok"),
        ("Result::Ok", "Ok"),
    ] {
        head = replace_path(&head, from, to);
    }
    let callee = head.trim_end_matches('(');
    let associated = callee.ends_with("::new") || callee.ends_with("::from");
    let standard = ["Box::new", "Rc::new", "Arc::new"]
        .iter()
        .any(|known| callee == *known || callee.ends_with(&format!("::{known}")));
    if associated && !standard {
        return None;
    }
    // A trailing comma before the closing delimiter adds no element
    // (`Some(_,)` is `Some(_)`; #8654).
    let after = squeeze(&after);
    let after = match after.strip_prefix(',') {
        Some(rest) if rest.len() == 1 => rest,
        _ => &after,
    };
    Some((inner, format!("{head}_{after}")))
}

/// `text` with the path `from` (not the tail of a longer name) spelled `to`.
fn replace_path(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut previous = None::<char>;
    while let Some(at) = rest.find(from) {
        let before = rest[..at].chars().next_back().or(previous);
        out.push_str(&rest[..at]);
        if before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_') {
            out.push_str(from);
        } else {
            out.push_str(to);
        }
        previous = from.chars().next_back();
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}

/// `text` without its `::<..>` generic arguments.
fn strip_path_generics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("::<") {
        out.push_str(&rest[..at]);
        let mut depth = 0usize;
        let mut end = None;
        for (index, byte) in rest.bytes().enumerate().skip(at + 2) {
            match byte {
                b'<' => depth += 1,
                b'>' if rest.as_bytes().get(index.wrapping_sub(1)) != Some(&b'-') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(end) => rest = &rest[end..],
            None => return text.to_string(),
        }
    }
    out.push_str(rest);
    out
}

/// The one expression `element` holds: no top-level comma, and the
/// repeated value of a repeat array (`x` in `[x; 3]`).
fn single_element(element: &str) -> Option<&str> {
    let masked = mask_comments_and_strings(element);
    let value = match top_level_semicolon(&masked) {
        Some(_) => repeated_value(element)?,
        None => element,
    };
    let value = value.trim_end();
    let value = value.strip_suffix(',').unwrap_or(value);
    (split_top_level_commas(value).len() == 1).then_some(value)
}

/// The repeated value of repeat-array contents (`x` in `x; 3`) when the
/// count is a nonzero integer literal. An empty or unknown-length repeat
/// may hold nothing, so it compares equal whatever the value is (review
/// of 6b1c3c4).
fn repeated_value(contents: &str) -> Option<&str> {
    let at = top_level_semicolon(&mask_comments_and_strings(contents))?;
    let count = contents.get(at + 1..)?.trim().replace('_', "");
    let digits = [
        "usize", "isize", "u64", "u32", "u16", "u8", "i64", "i32", "i16", "i8",
    ]
    .iter()
    .find_map(|suffix| count.strip_suffix(suffix))
    .unwrap_or(&count);
    let nonzero = !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.bytes().any(|byte| byte != b'0');
    nonzero.then(|| contents.get(..at)).flatten()
}

/// Where masked `text` has a `;` outside any brackets (`[x; 3]`).
fn top_level_semicolon(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// The types a `bool` converts to without losing it, through `as` or
/// `From`.
const BOOL_CARRYING_TYPES: [&str; 13] = [
    "bool", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// Whether `text` has no top-level binary operator the bool rules read.
fn is_single_operand(text: &str) -> bool {
    split_top_level_conjuncts(text).len() == 1
        && !has_top_level_disjunction(text)
        && top_level_comparison_operator(text).is_none()
        && !has_top_level_relational_operator(text)
        && !has_top_level_bitwise_operator(text)
        && conjoin_single_ampersands(text) == text
}

/// Whether one conjunct of a chain asserted true states only a relation: a
/// negated test (`!matches!(..)`, `!(a == b)`, `(a == b) == false`) or a
/// `!=` or relational comparison, through any literal comparison
/// (`(r != Err(E::Bad)) == true`). A negated bool value (`x == false`,
/// `!x`) pins it, like `!is_valid(x)`.
fn conjunct_states_relation(conjunct: &str) -> bool {
    let (core, negated, _) = strip_negations(conjunct.trim());
    let relational = has_top_level_relational_operator(core);
    let masked = mask_comments_and_strings(core);
    let holds_test = relational
        || masked.contains("matches!")
        || masked.contains("==")
        || masked.contains("!=")
        || holds_comparison_call(&masked);
    (negated && holds_test)
        || relational
        // `^` and `|` may invert or discard a comparison call
        // (`flag ^ r.ne(&x)`), as they do an operator comparison.
        || (holds_comparison_call(&masked)
            && top_level_comparison_operator(core).is_none()
            && has_top_level_bitwise_operator(core))
        || method_comparison(core).is_some_and(|method| method != "eq" || negated)
        || top_level_comparison_operator(core).and_then(|(at, width)| core.get(at..at + width))
            == Some("!=")
}

/// Whether an equality macro, or a boolean assertion whose whole condition
/// is an `==` or `!=`, compares a boolean-valued test with a side that is no
/// boolean literal (`assert_eq!(r == Err(E::Bad), expected)`,
/// `assert_eq!(matches!(r, Err(E::Bad)).eq(&true), expected)`; #8006). The
/// other side may be `false`, so the test may be asserted false: like a
/// `matches!` compared with a non-literal, it fails closed.
fn compares_test_with_non_literal(line: &str) -> bool {
    let comparison = assertion_comparison(line);
    let (left, right): (&str, &str) = match &comparison {
        Some(AssertionComparison::Operands { left, right, .. }) => (left, right),
        Some(AssertionComparison::Condition(condition)) => {
            let Some(sides) = whole_comparison_sides(condition) else {
                return false;
            };
            sides
        }
        None => return false,
    };
    sides_compare_test_with_non_literal(left, right)
}

/// `compares_test_with_non_literal` for the two sides of one comparison.
fn sides_compare_test_with_non_literal<'a>(mut left: &'a str, mut right: &'a str) -> bool {
    let literal = |side: &str| literal_spelling_value(&mask_comments_and_strings(side)).is_some();
    // A literal side asserts the other side's comparison, so that
    // comparison is read in turn (`assert_eq!((r == Err(E::Bad)) as u8 == 0,
    // true)`; review of #8110).
    loop {
        (left, right) = (
            peel_references_and_groups(left),
            peel_references_and_groups(right),
        );
        // A statement block is the value its tail holds
        // (`{ let a = 1; a == b }`; #8615).
        if block_tail(left) != left {
            left = block_tail(left);
            continue;
        }
        if block_tail(right) != right {
            right = block_tail(right);
            continue;
        }
        // `Some(..).unwrap()` and `Ok(..).expect(..)` return what they hold.
        if let Some(inner) = unwrapped_wrapper_argument(left) {
            left = inner;
            continue;
        }
        if let Some(inner) = unwrapped_wrapper_argument(right) {
            right = inner;
            continue;
        }
        // The same wrapper shape around both sides compares what it holds
        // (`Some(x == 3)` against `Some(true)`); any other wrapper around a
        // test fails closed (`Wrapper(r == Err(E::Bad))` against `true`,
        // `Foo::new(..)` against `Foo::new(true)`; review of ed1a892ca).
        if let (Some((left_inner, left_shape)), Some((right_inner, right_shape))) = (
            shaped_wrapper_argument(left),
            shaped_wrapper_argument(right),
        ) && left_shape == right_shape
        {
            (left, right) = (left_inner, right_inner);
            continue;
        }
        // The same constructor around both sides compares what it wraps
        // (`Some(r == Err(E::Bad))` against `Some(expected)`; #8101).
        if let Some(inner) = shared_constructor_arguments(left, right) {
            (left, right) = inner;
            continue;
        }
        // Two sequences of the same length are equal when every element
        // pair is, so each pair is read on its own
        // (`vec![r == Err(E::Bad)]` against `vec![expected]`; #8101).
        if let (Some(left), Some(right)) = (sequence_elements(left), sequence_elements(right)) {
            // Sequences of different lengths (a repeat array against a list)
            // pair no elements, so any test in them fails closed (review of
            // 6b1c3c4).
            if left.len() != right.len() {
                return left
                    .iter()
                    .chain(&right)
                    .any(|element| is_bool_test(element) || holds_wrapped_test(element));
            }
            // A test paired with anything but `true` may be asserted false
            // (`[r == Err(E::Bad), x == 1]` against `[false, true]`).
            let not_true =
                |side: &str| literal_spelling_value(&mask_comments_and_strings(side)) != Some(true);
            return left.iter().zip(&right).any(|(left, right)| {
                (is_bool_test(left) && not_true(right))
                    || (is_bool_test(right) && not_true(left))
                    || sides_compare_test_with_non_literal(left, right)
            });
        }
        // Any other wrapper around a test fails closed: its equality does
        // not say the test held.
        let true_literal =
            |side: &str| literal_spelling_value(&mask_comments_and_strings(side)) == Some(true);
        if holds_wrapped_test(left)
            || holds_wrapped_test(right)
            || holds_member_test(left, true_literal(right))
            || holds_member_test(right, true_literal(left))
        {
            return true;
        }
        let other = match (literal(left), literal(right)) {
            (false, false) => {
                return (is_bool_test(left) && !holds_only_closures(left))
                    || (is_bool_test(right) && !holds_only_closures(right))
                    || arithmetic_over_test(left)
                    || arithmetic_over_test(right)
                    || indexed_by_test(left)
                    || indexed_by_test(right);
            }
            (true, false) => right,
            (false, true) => left,
            (true, true) => return false,
        };
        if arithmetic_over_test(other) || indexed_by_test(other) {
            return true;
        }
        let (core, _, _) = strip_negations(other);
        let Some(sides) = whole_comparison_sides(core) else {
            return false;
        };
        (left, right) = sides;
    }
}

/// The elements of `side` when it is one array or `vec!` literal
/// (`[a, b]`, `vec![a, b]`).
fn sequence_elements(side: &str) -> Option<Vec<String>> {
    let side = side.trim();
    let array = side.strip_prefix("vec!").map_or(side, str::trim_start);
    let contents = super::arguments::delimited_contents_at(array, 0)
        .filter(|contents| array.starts_with('[') && contents.len() + 2 == array.len())
        .or_else(|| tuple_contents(side).map(str::to_string))?;
    // A repeat array holds one value (`[x; 2]`), compared with the other
    // side's repeated value.
    if let Some(value) = repeated_value(&contents) {
        return Some(vec![value.to_string()]);
    }
    // An empty or unknown-length repeat has no elements to pair.
    if top_level_semicolon(&mask_comments_and_strings(&contents)).is_some() {
        return None;
    }
    let mut elements = super::arguments::split_top_level_commas(&contents);
    // A trailing comma ends the list; it adds no element (`vec![true,]`).
    if elements.len() > 1 && elements.last().is_some_and(|last| last.trim().is_empty()) {
        elements.pop();
    }
    Some(elements)
}

/// Whether `side` indexes something by a test
/// (`table[(r == Err(E::Bad)) as usize]`; #8101). The table may hold the same
/// value at both positions, so the lookup no longer says whether the test
/// held, whatever it is compared with.
fn indexed_by_test(side: &str) -> bool {
    let masked = mask_comments_and_strings(side);
    let mut depth = 0usize;
    let mut open_at = None;
    for (at, ch) in masked.char_indices() {
        match ch {
            '(' | '{' => depth += 1,
            ')' | '}' => depth = depth.saturating_sub(1),
            '[' => {
                if depth == 0 {
                    open_at = Some(at);
                }
                depth += 1;
            }
            ']' => {
                depth = depth.saturating_sub(1);
                // Every top-level bracket group is read, whatever follows it
                // (`table[test].name`, `table[test][0]`).
                if let (0, Some(open)) = (depth, open_at.take()) {
                    let indexes_a_value = masked[..open]
                        .trim_end()
                        .chars()
                        .next_back()
                        .is_some_and(|c| {
                            crate::analysis::is_name_letter(c) || matches!(c, '_' | ')' | ']')
                        });
                    let index = masked[open + 1..at].trim();
                    if indexes_a_value
                        && (is_bool_test(index)
                            || bool_preserving_operand(index).is_some_and(is_bool_test))
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `side` is arithmetic over an integer-cast test and another
/// non-literal term (`k * (r == Err(E::Bad)) as u32`; #8101). The other term
/// may be zero, so the sum or product no longer says whether the test held,
/// whatever it is compared with.
fn arithmetic_over_test(side: &str) -> bool {
    let masked = mask_comments_and_strings(side);
    let terms = arithmetic_terms(&masked);
    if terms.len() < 2 {
        return false;
    }
    let literal = |term: &str| {
        let term = unwrap_parentheses(term.trim());
        literal_spelling_value(term).is_some()
            || (term.starts_with(|c: char| c.is_ascii_digit())
                && term
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '.')))
    };
    let Some(test) = terms
        .iter()
        .position(|term| bool_preserving_operand(term).is_some_and(is_bool_test))
    else {
        return false;
    };
    terms
        .iter()
        .enumerate()
        .any(|(index, term)| index != test && !literal(term))
}

/// The terms of `text` split at its binary `+ - * / %` operators outside any
/// group. An operator with no operand before it (a deref or a negation) and
/// the `->` arrow do not split.
fn arithmetic_terms(text: &str) -> Vec<&str> {
    let mut terms = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut previous: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '+' | '-' | '*' | '/' | '%' if depth == 0 => {
                let after_operand = previous.is_some_and(|p| {
                    crate::analysis::is_name_letter(p) || matches!(p, '_' | ')' | ']' | '}')
                });
                let arrow = ch == '-' && chars.peek().is_some_and(|&(_, next)| next == '>');
                if after_operand && !arrow {
                    if let Some(term) = text.get(start..index) {
                        terms.push(term.trim());
                    }
                    start = index + ch.len_utf8();
                    previous = None;
                    continue;
                }
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            previous = Some(ch);
        }
    }
    if let Some(term) = text.get(start..) {
        terms.push(term.trim());
    }
    terms
}

/// The arguments of `left` and `right` when both are one call of the same
/// value constructor with one argument (`Some(a)` and `Some(b)`). Equal
/// wrappers are equal exactly when what they wrap is, so a comparison of the
/// wrappers is a comparison of the arguments.
fn shared_constructor_arguments<'a>(left: &'a str, right: &'a str) -> Option<(&'a str, &'a str)> {
    let argument = |side: &'a str, constructor: &str| {
        let rest = side.strip_prefix(constructor)?.trim_start();
        let contents = super::arguments::parenthesized_contents(rest)?;
        (super::arguments::split_top_level_commas(contents).len() == 1).then_some(contents)
    };
    ["Some", "Ok", "Err"]
        .iter()
        .find_map(|constructor| Some((argument(left, constructor)?, argument(right, constructor)?)))
}

/// The two sides of `condition` when its whole is one `==` or `!=`
/// comparison, not a chain of `||` or `&&`.
fn whole_comparison_sides(condition: &str) -> Option<(&str, &str)> {
    let condition = unwrap_parentheses(condition.trim());
    if has_top_level_disjunction(condition) || split_top_level_conjuncts(condition).len() > 1 {
        return None;
    }
    let (at, width) = top_level_comparison_operator(condition)?;
    Some((condition.get(..at)?, condition.get(at + width..)?))
}

/// Whether `side`, through the spellings `strip_negations` peels, is a
/// test: a top-level comparison, `||` or `&&`, a comparison call, a whole
/// `matches!`, or a `^`, `|` or `&` over a comparison or pattern
/// (`(r == Err(E::Bad)) ^ flag`, `matches!(..) & flag`). A bitwise
/// operator over plain values is no test (`flags & MASK`, `n & (n - 1)` pin
/// a value).
fn is_bool_test(side: &str) -> bool {
    let (core, _, _) = strip_negations(side);
    // A comparison inside a call's arguments is the callee's input, not an
    // operand of the bitwise operator (`flags | compute(|v| v == 1)`; #8101).
    let masked = blank_call_arguments(&mask_comments_and_strings(core));
    let holds_test = masked.contains("matches!")
        || masked.contains("==")
        || masked.contains("!=")
        || holds_comparison_call(&masked);
    top_level_comparison_operator(core).is_some()
        || has_top_level_relational_operator(core)
        || has_top_level_disjunction(core)
        || split_top_level_conjuncts(core).len() > 1
        || method_comparison(core).is_some()
        || is_whole_pattern(core)
        || (holds_test
            && (has_top_level_bitwise_operator(core)
                || split_top_level_conjuncts(&conjoin_single_ampersands(core)).len() > 1))
}

/// Masked `text` with the inside of every call's argument list blanked: a
/// parenthesis after a callee (see `strip_grouping_opens`) opens arguments,
/// and the callee and its parentheses stay (`r.eq(  )`). Grouping
/// parentheses, macro arguments (`matches!(..)`) and the argument of a
/// call that carries a test through (`bool::from(..)`, `From::from(..)`,
/// `Not::not(..)`) keep their contents.
fn blank_call_arguments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut call_depth = 0usize;
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        if call_depth > 0 {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    if depth < call_depth {
                        call_depth = 0;
                        out.push(ch);
                        continue;
                    }
                }
                _ => {}
            }
            out.push(' ');
            continue;
        }
        match ch {
            '(' => {
                depth += 1;
                let head = text.get(..index).unwrap_or_default();
                if opens_call_after(head) && !carries_test_through(head) {
                    call_depth = depth;
                }
            }
            '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        out.push(ch);
    }
    out
}

/// Whether `head` ends with a path callee that passes its argument's test
/// through: a conversion (`bool::from`, `From::from`, `Into::<u8>::into`)
/// or a negation (`Not::not`). Reading such a call as opaque would hide the
/// test from the bitwise operator around it (review of #8101).
fn carries_test_through(head: &str) -> bool {
    let head = head.trim_end();
    let path = head.trim_end_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
    let name = head.get(path.len()..).unwrap_or_default();
    matches!(name, "from" | "into" | "not") && path.trim_end().ends_with("::")
}

/// The non-literal operand of a comparison with a boolean literal, whether
/// the assertion states that operand is true, and whether the comparison is
/// a boolean assertion's whole condition rather than an equality macro's
/// operands.
fn compared_with_bool_literal(line: &str) -> Option<(String, bool, bool, String)> {
    let literal = |side: &str| literal_spelling_value(&mask_comments_and_strings(side));
    let pick = |left: &str, right: &str, not_equal: bool| match (literal(left), literal(right)) {
        (None, Some(value)) => Some((left.to_string(), value != not_equal, right.to_string())),
        (Some(value), None) => Some((right.to_string(), value != not_equal, left.to_string())),
        _ => None,
    };
    match assertion_comparison(line)? {
        AssertionComparison::Operands {
            not_equal,
            left,
            right,
        } => pick(&left, &right, not_equal)
            .map(|(operand, positive, literal)| (operand, positive, false, literal)),
        AssertionComparison::Condition(condition) => {
            let condition = unwrap_parentheses(condition.trim());
            // `a && b == true` compares only `b`; the chain rules read it.
            if has_top_level_disjunction(condition)
                || split_top_level_conjuncts(condition).len() > 1
            {
                return None;
            }
            let (at, width) = top_level_comparison_operator(condition)?;
            let not_equal = condition.get(at..at + width) == Some("!=");
            pick(
                condition.get(..at)?,
                condition.get(at + width..)?,
                not_equal,
            )
            .map(|(operand, positive, literal)| (operand, positive, true, literal))
        }
    }
}

/// Whether a `<`, `>`, `<=` or `>=` comparison sits outside every
/// delimiter, string and comment. A turbofish (`::<u8>`), `->`, `=>`, `<-`
/// and the shifts `<<` and `>>` are not comparisons.
fn has_top_level_relational_operator(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut generics = 0usize;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let previous = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
        let next = bytes.get(index + 1).copied();
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'<' | b'>' if depth == 0 && generics == 0 && next == Some(byte) => {
                // A shift, not a comparison.
                index += 2;
                continue;
            }
            // Inside a turbofish every `<` opens and every `>` closes a
            // generic, so `Vec::<Vec<u8>>` closes both levels.
            // A `<` after `::`, at the start, or after an operator or `(`
            // opens a turbofish or qualified path (`<T as Tr>::f`).
            b'<' if depth == 0 && (generics > 0 || opens_generics(text, &masked, index)) => {
                generics += 1;
            }
            b'<' if depth == 0 && generics == 0 && next != Some(b'-') => return true,
            // The `>` of a `->` inside generics (`fn() -> u8`) closes nothing.
            b'>' if depth == 0 && generics > 0 && previous != Some(b'-') => generics -= 1,
            b'>' if depth == 0 && !matches!(previous, Some(b'-' | b'=')) => return true,
            _ => {}
        }
        index += 1;
    }
    false
}

/// Whether the `<` at `index` opens generics: it follows `::`, starts the
/// text, or follows an operator, `(` or `,` rather than an operand. A string
/// or char literal masks to spaces, so `text` decides whether one ends the
/// head (`"x+" < s` compares).
fn opens_generics(text: &str, masked: &str, index: usize) -> bool {
    let literal_operand = text
        .get(..index)
        .unwrap_or_default()
        .trim_end()
        .ends_with(['"', '\'', '#']);
    let head = masked.get(..index).unwrap_or_default().trim_end();
    if literal_operand {
        return false;
    }
    head.is_empty()
        || head.ends_with("::")
        || head.ends_with(['=', '!', '&', '|', '(', ',', '^', '+', '-', '*', '/', '%'])
}

/// Whether `^` or `|` (not `||`) sits outside every delimiter, string and
/// comment. A closure parameter list is not an operator.
fn has_top_level_bitwise_operator(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let trimmed = masked.trim_start();
    // A closure parameter list is not an operator.
    let is_move_closure = trimmed
        .strip_prefix("move")
        .is_some_and(|rest| rest.trim_start().starts_with('|'));
    if trimmed.starts_with('|') || is_move_closure {
        return false;
    }
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let previous = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
        let next = bytes.get(index + 1).copied();
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'&' | b'|' if depth == 0 && next == Some(byte) => {
                index += 2;
                continue;
            }
            b'^' if depth == 0 => return true,
            // A single `&` is a non-short-circuit conjunction: like `&&` it
            // requires both sides, so it neither inverts nor discards one;
            // `conjoin_single_ampersands` reads it as one.
            b'|' if depth == 0
                && previous.is_some_and(|byte| {
                    (byte.is_ascii_alphanumeric() || !byte.is_ascii())
                        || matches!(byte, b')' | b']' | b' ' | b'_')
                })
                && masked
                    .get(..index)
                    .is_some_and(|head| !head.trim().is_empty()) =>
            {
                return true;
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// Whether a boolean assertion's condition uses a `matches!` as an operand
/// the classifier does not read: of `^`, `|`, `<`, `>`, `<=` or `>=`
/// (`matches!(..) ^ true`), as an argument of a call that is the whole
/// condition (`Not::not(matches!(..))`, `check::<bool>(1, matches!(..))`,
/// directly or through nested calls), or in an `if`, `while` or `match`
/// condition anywhere in it. Each can invert or discard the pattern, so the caller caps the
/// reading. A `matches!` in a closure body, compared with `==` or `!=`,
/// negated, joined by `&&` or `||`, or whose call result is read again
/// (`foo(matches!(..)).is_ok()`, `matches!(build(matches!(..)), Ok(_))`) is
/// read by the other rules.
pub(super) fn contains_unread_pattern_operand(line: &str) -> bool {
    let Some((_, condition)) = boolean_assertion_macro_condition(line) else {
        return false;
    };
    let masked = mask_comments_and_strings(&condition);
    let spans = pattern_invocation_spans(&condition);
    if spans.is_empty() {
        return false;
    }
    // A negation of the whole condition, through any grouping, block,
    // `.not()` or negating literal call, excludes whatever pattern it holds
    // (`!(flag || matches!(..))`, `!{ matches!(..) }`,
    // `Some(matches!(..)).unwrap().not()`, `(matches!(..),).0.eq(&false)`;
    // #8006). A `!` or `.not()` directly on the pattern is the
    // negated-pattern rules' to read, so a negated conjunct still drops.
    let (_, negated, _) = strip_negations(&condition);
    if negated && !contains_negated_pattern(line) {
        return true;
    }
    let head = unwrap_parentheses(masked.trim());
    if ["if", "while", "match"].iter().any(|keyword| {
        head.strip_prefix(keyword)
            .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_whitespace() || ch == '('))
    }) {
        return true;
    }
    if call_argument_pattern(&masked) {
        return true;
    }
    spans.into_iter().any(|(start, end)| {
        let before = masked.get(..start).unwrap_or_default().trim_end();
        // Grouping parentheses and one-expression blocks pass the pattern
        // through (`flag ^ { matches!(..) }`; #8006); a call's parenthesis
        // does not (`foo::<T>(matches!(..))`; #8101).
        let unopened = strip_grouping_opens(before);
        let after = masked
            .get(end..)
            .unwrap_or_default()
            .trim_start_matches(|ch: char| ch.is_whitespace() || ch == ')' || ch == '}');
        unread_operator_before(unopened)
            || binary_bar_before(unopened)
            || in_keyword_condition(before)
            || after.starts_with(['^', '<', '>'])
            || (after.starts_with('|') && !after.starts_with("||"))
            // A cast reads the bool as a number (`matches!(..) as u8 == 0`).
            || after
                .strip_prefix("as")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace))
            || method_on_pattern(before, masked.get(end..).unwrap_or_default())
    })
}

/// Whether `text` is one `matches!` invocation and nothing else but
/// comments and whitespace (`/* c */ matches!(..)`). A nested `matches!`
/// inside its arguments still leaves it whole.
fn is_whole_pattern(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    pattern_invocation_spans(text).iter().any(|&(start, end)| {
        masked
            .get(..start)
            .is_some_and(|head| head.trim().is_empty())
            && masked.get(end..).is_some_and(|tail| tail.trim().is_empty())
    })
}

/// Whether masked `text` spells a comparison as a call anywhere
/// (`r.eq(&Err(E::Bad)) ^ true`, `PartialOrd::lt(&a, &b) | flag`; #7931),
/// including through any path (`Result::ne(&r, &x) ^ flag`,
/// `<_ as PartialEq>::ne(..)`; #7993).
fn holds_comparison_call(text: &str) -> bool {
    text.contains("PartialEq::")
        || text.contains("PartialOrd::")
        || ["eq", "ne", "lt", "le", "gt", "ge"].iter().any(|name| {
            // A method call or its turbofish follows the name; after a path
            // `::name` only a call does, since `helpers::eq::value()` names
            // a module.
            let called = |rest: &str, turbofish: bool| {
                let rest = rest.trim_start();
                rest.starts_with('(') || (turbofish && rest.starts_with(':'))
            };
            text.match_indices(&format!(".{name}"))
                .any(|(at, matched)| {
                    text.get(at + matched.len()..)
                        .is_some_and(|rest| called(rest, true))
                })
                || text
                    .match_indices(&format!("::{name}"))
                    .any(|(at, matched)| {
                        text.get(at + matched.len()..)
                            .is_some_and(|rest| called(rest, false))
                    })
        })
}

/// Whether a method is called on the `matches!` result itself, through only
/// the parentheses or one-expression blocks that wrap it (`matches!(..).eq(&false)`,
/// `(matches!(..)).then(|| false)`; #7931). A method can compare, invert or
/// discard the bool, so the pattern is not read. A method after a call that
/// takes the `matches!` as an argument (`xs.iter().filter(|x| matches!(..))
/// .count()`) is the call's, not the pattern's.
fn method_on_pattern(before: &str, after: &str) -> bool {
    // Only grouping parentheses and one-expression blocks wrap the pattern
    // (`({ matches!(..) }).then(..)`). A `(` after a name, `!` or closing
    // delimiter opens a call (`foo(matches!(..)).is_ok()`), and a `{` after
    // one opens a closure, `if` or `match` body (`|| { matches!(..) }`).
    let mut closers = Vec::new();
    let mut head = before.trim_end();
    while let Some((rest, closer)) = head
        .strip_suffix('(')
        .map(|rest| (rest, ')'))
        .or_else(|| head.strip_suffix('{').map(|rest| (rest, '}')))
    {
        let rest = rest.trim_end();
        if rest.ends_with(|ch: char| {
            crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '!' | ')' | ']' | '>' | '|')
        }) {
            break;
        }
        closers.push(closer);
        head = rest;
    }
    let mut rest = after.trim_start();
    let mut open = closers.as_slice();
    while let Some((closer, outer)) = open.split_first() {
        match rest.strip_prefix(*closer) {
            Some(next) => {
                rest = next.trim_start();
                open = outer;
            }
            None => break,
        }
    }
    rest.starts_with('.')
        && !rest.starts_with("..")
        && !(head.is_empty() && asserts_pattern_through_literal_calls(rest, open))
}

/// Whether `rest`, the method chain on a `matches!` result that starts the
/// condition, is only `eq` or `ne` calls against boolean literals that keep
/// the pattern's polarity (`.eq(&true)`, `.ne(&false)`,
/// `.eq(&false).eq(&false)`), followed by nothing but the `open` wrappers'
/// closers. Such a chain is the whole condition and asserts the pattern; any
/// other method, operator, enclosing call or chain (`flag && ..`,
/// `Not::not(..)`), or odd number of negations leaves it unread.
fn asserts_pattern_through_literal_calls(mut rest: &str, open: &[char]) -> bool {
    let mut negated = false;
    let mut calls = 0;
    while let Some(method) = rest.strip_prefix('.') {
        let Some((name, tail)) = ["eq", "ne"].iter().find_map(|name| {
            method
                .strip_prefix(name)
                .map(|tail| (*name, tail.trim_start()))
        }) else {
            return false;
        };
        let Some(close) = closing_parenthesis(tail) else {
            return false;
        };
        let Some(value) = tail.get(1..close).and_then(literal_spelling_value) else {
            return false;
        };
        negated ^= value == (name == "ne");
        calls += 1;
        rest = tail.get(close + 1..).unwrap_or_default().trim_start();
    }
    for closer in open {
        match rest.strip_prefix(*closer) {
            Some(next) => rest = next.trim_start(),
            None => return false,
        }
    }
    calls > 0 && !negated && rest.trim().is_empty()
}

/// The index of the `)` that closes the `(` starting `text`.
fn closing_parenthesis(text: &str) -> Option<usize> {
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b')').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `before` (masked) ends inside the condition or scrutinee of an
/// `if`, `while` or `match` keyword whose condition is still open there
/// (`flag == if ready && matches!(..) { false } else { true }`).
fn in_keyword_condition(before: &str) -> bool {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    // `#` joins `r#match`, a raw identifier, not a keyword.
    let joins = |ch: char| is_word(ch) || ch == '#';
    ["if", "while", "match"].iter().any(|keyword| {
        before.match_indices(keyword).any(|(at, _)| {
            let starts_word = before.get(..at).is_none_or(|head| !head.ends_with(joins));
            let ends_word = before
                .get(at + keyword.len()..)
                .is_some_and(|rest| !rest.starts_with(is_word));
            starts_word
                && ends_word
                && condition_still_open(before.get(at + keyword.len()..).unwrap_or_default())
        })
    })
}

/// Whether `rest`, the text after a keyword, stays inside that keyword's
/// condition: it never closes the group holding the keyword (a guard in an
/// earlier `matches!(..)`) and opens no `{` block at the keyword's level.
fn condition_still_open(rest: &str) -> bool {
    let mut depth = 0usize;
    for byte in rest.bytes() {
        match byte {
            b'{' if depth == 0 => return false,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    true
}

/// `text` with each top-level binary `&` (not `&&`, not a borrow) spelled
/// `&&`, so the conjunct rules read it. `&` binds tighter than a comparison,
/// so beside a top-level comparison it is a bitwise operand (`a & mask ==
/// b`) and stays.
fn conjoin_single_ampersands(text: &str) -> String {
    if top_level_comparison_operator(text).is_some() || has_top_level_relational_operator(text) {
        return text.to_string();
    }
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut out = String::with_capacity(text.len() + 4);
    let mut depth = 0usize;
    let mut copied = 0;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let next = bytes.get(index + 1).copied();
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'&' if next == Some(b'&') => {
                index += 2;
                continue;
            }
            b'&' if depth == 0 => {
                let head = text.get(..index).unwrap_or_default();
                let binary = head.trim_end().ends_with(|ch: char| {
                    crate::analysis::is_name_letter(ch)
                        || matches!(ch, '_' | ')' | ']' | '}' | '?' | '"' | '\'')
                });
                if binary {
                    out.push_str(text.get(copied..index).unwrap_or_default());
                    out.push_str("&&");
                    copied = index + 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    out
}

/// Whether `before` (masked) ends with a binary single `|`
/// (`ready | matches!(..)`), not `||` or the closing bar of a closure
/// parameter list (`|x| matches!(..)`). An opening closure bar follows an
/// operator or group start; a binary bar follows an operand.
fn binary_bar_before(before: &str) -> bool {
    let unopened = before.trim_end_matches(|ch: char| ch.is_whitespace() || ch == '(');
    if !unopened.ends_with('|') || unopened.ends_with("||") {
        return false;
    }
    // Scan only the innermost group still open at the pattern.
    let mut depth = 0usize;
    let mut start = 0;
    for (at, byte) in unopened.bytes().enumerate().rev() {
        match byte {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' if depth == 0 => {
                start = at + 1;
                break;
            }
            b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
    }
    let group = unopened.get(start..).unwrap_or_default();
    let mut depth = 0usize;
    let mut in_params = false;
    let mut binary = false;
    let mut index = 0;
    let bytes = group.as_bytes();
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 && !in_params && bytes.get(index + 1) == Some(&b'|') => {
                binary = false;
                index += 2;
                continue;
            }
            b'|' if depth == 0 && in_params => {
                in_params = false;
                binary = false;
            }
            b'|' if depth == 0 => {
                let head = group.get(..index).unwrap_or_default().trim_end();
                let operand_end = head.ends_with(|ch: char| {
                    crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ')' | ']' | '}' | '?')
                }) && !head.ends_with("move")
                    && !head.ends_with("return");
                binary = operand_end;
                in_params = !operand_end;
            }
            _ => {}
        }
        index += 1;
    }
    binary
}

/// `before` (masked) without the grouping parentheses and block braces that
/// open right before an operand. A parenthesis after a callee (a name, a
/// call or index result, or a turbofish such as `foo::<T>`) opens a call's
/// arguments, so it stays.
fn strip_grouping_opens(before: &str) -> &str {
    let mut text = before.trim_end();
    loop {
        if let Some(rest) = text.strip_suffix('{') {
            text = rest.trim_end();
        } else if let Some(rest) = text.strip_suffix('(') {
            let head = rest.trim_end();
            if opens_call_after(head) {
                return text;
            }
            text = head;
        } else {
            return text;
        }
    }
}

/// Whether a parenthesis right after `head` (masked) opens a call's
/// arguments: `head` ends with a callee (a name, a call or index result, or
/// a turbofish such as `foo::<T>`) and not with a keyword.
fn opens_call_after(head: &str) -> bool {
    let head = head.trim_end();
    (head.ends_with(|ch: char| {
        crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ')' | ']' | '?')
    }) && !ends_with_keyword(head))
        || closes_turbofish(head)
}

/// Whether `text` ends with a keyword after which a parenthesis groups an
/// expression rather than opening call arguments (`if (..)`, `match (..)`).
fn ends_with_keyword(text: &str) -> bool {
    let head = text.trim_end_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
    let word = text.get(head.len()..).unwrap_or_default();
    !head.ends_with("r#")
        && matches!(
            word,
            "if" | "while" | "match" | "return" | "in" | "else" | "break" | "yield" | "mut"
        )
}

/// Whether `text` ends with the `>` of a turbofish (`foo::<T>`,
/// `Vec::<Vec<u8>>`): its matching `<` follows `::`.
fn closes_turbofish(text: &str) -> bool {
    without_turbofish(text).is_some()
}

/// `text` without the turbofish that ends it (`Ok::<bool, ()>` → `Ok`).
fn without_turbofish(text: &str) -> Option<&str> {
    if !text.ends_with('>') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    // A const-generic block (`foo::<{ N > 1 }>`) is one argument, and the
    // `>` of a `->` closes no angle (as in `is_path_head`).
    let mut blocks = 0usize;
    for (index, &byte) in bytes.iter().enumerate().rev() {
        match byte {
            b'}' => blocks += 1,
            b'{' => blocks = blocks.saturating_sub(1),
            _ if blocks > 0 => {}
            b'>' if index == 0 || bytes.get(index - 1) != Some(&b'-') => depth += 1,
            b'<' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text.get(..index)?.trim_end().strip_suffix("::");
                }
            }
            _ => {}
        }
    }
    None
}

fn unread_operator_before(before: &str) -> bool {
    match before.as_bytes().last() {
        Some(b'^' | b'<') => true,
        Some(b'>') => !(before.ends_with("->") || before.ends_with("=>")),
        Some(b'=') => before.ends_with("<=") || before.ends_with(">="),
        _ => false,
    }
}

/// Whether `expression` (masked) is a call, through parentheses, `!` and
/// `&`, with a whole `matches!` among its arguments, directly or as an
/// argument of a nested call. The callee is a path, method chain, turbofish
/// (`check::<bool>`) or call or index result (`make()`, `checks[0]`), never a
/// macro (`matches!(build(..), ..)`) or an expression with an operator.
fn call_argument_pattern(expression: &str) -> bool {
    let mut text = unwrap_parentheses(expression.trim());
    while let Some(rest) = text.strip_prefix(['!', '&']) {
        text = unwrap_parentheses(rest.trim());
    }
    let Some(open) = final_group_open(text) else {
        return false;
    };
    let (Some(callee), Some(arguments)) = (
        text.get(..open),
        text.get(open + 1..text.len().saturating_sub(1)),
    ) else {
        return false;
    };
    if !is_callee(callee) {
        return false;
    }
    split_top_level_commas(arguments).iter().any(|argument| {
        let mut argument = unwrap_parentheses(argument.trim());
        while let Some(rest) = argument.strip_prefix(['!', '&']) {
            argument = unwrap_parentheses(rest.trim());
        }
        is_complete_macro_invocation(argument, "matches!") || call_argument_pattern(argument)
    })
}

/// Where the parenthesis group that ends `text` opens, when `text` ends with
/// `)`.
fn final_group_open(text: &str) -> Option<usize> {
    if !text.ends_with(')') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for index in (0..bytes.len()).rev() {
        match bytes.get(index) {
            Some(b')' | b']' | b'}') => depth += 1,
            Some(b'(' | b'[' | b'{') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (bytes.get(index) == Some(&b'(')).then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `callee` (masked) is a call target with no operator at its top
/// level: identifiers, `::`, `.`, a turbofish, and call or index groups.
fn is_callee(callee: &str) -> bool {
    let callee = callee.trim_end();
    if callee.is_empty() || callee.ends_with('!') || callee.ends_with("->") {
        return false;
    }
    let mut depth = 0usize;
    callee.chars().all(|ch| match ch {
        '(' | '[' | '{' => {
            depth += 1;
            true
        }
        ')' | ']' | '}' => {
            depth = depth.saturating_sub(1);
            true
        }
        _ if depth > 0 => true,
        _ => crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ':' | '.' | '<' | '>' | ','),
    })
}

/// For a boolean assertion whose condition is a top-level `&&` chain with at
/// least one conjunct holding an unread `matches!` operand, the same
/// assertion over only the other conjuncts (`None` when the condition is not
/// such a chain, and an empty string when no other conjunct remains). The
/// conjunct with the unread pattern pins nothing, but the others are still
/// required, so they decide the reading, as beside a negated pattern.
pub(super) fn unread_pattern_conjunct_rest(line: &str) -> Option<String> {
    let (macro_name, condition) = boolean_assertion_macro_condition(line)?;
    let condition = unwrap_parentheses(condition.trim());
    if has_top_level_disjunction(condition) {
        return None;
    }
    let conjuncts = split_top_level_conjuncts(condition);
    let unread = |conjunct: &str| {
        contains_unread_pattern_operand(&format!("{macro_name}({}\n);", conjunct.trim()))
    };
    if conjuncts.len() < 2 || !conjuncts.iter().any(|conjunct| unread(conjunct)) {
        return None;
    }
    let rest = conjuncts
        .iter()
        .filter(|conjunct| !unread(conjunct))
        .map(|conjunct| conjunct.trim())
        .collect::<Vec<_>>();
    if rest.is_empty() {
        return Some(String::new());
    }
    // Each conjunct ends its own line, so a trailing `//` comment on one
    // cannot swallow the next conjunct or the closing `);`.
    Some(format!("{macro_name}({}\n);", rest.join("\n && ")))
}

#[cfg(test)]
mod tests;
