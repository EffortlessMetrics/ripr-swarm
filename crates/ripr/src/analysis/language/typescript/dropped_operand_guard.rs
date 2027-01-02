//! #16969: a change that only drops (or adds) one operand of a `&&` / `||`
//! chain needs a tested input on which that operand decides the result.
//!
//! #20455: the same shape on an early-return `if` must not be read as an
//! added value fallback (`|| !deep` is not `|| ''`).
//!
//! `ArrayBuffer.isView(p) && !(p instanceof DataView)` becoming
//! `ArrayBuffer.isView(p)` changes the result only for an input where the
//! kept operands leave the outcome open and the dropped one closes it: a
//! `DataView`. An exact assertion on `isTyped(new Uint8Array())` and
//! `isTyped([])` passes on both versions, however exact the matcher is,
//! because reaching the owner with a `true` and a `false` result says nothing
//! about the dropped conjunct. So an `exposed` ladder result whose change is
//! one boolean operand keeps its credit only when an observed owner call's
//! literal arguments make the old and the new expression evaluate to
//! different values; otherwise it reads `weakly_exposed`.

use super::*;

/// One operand of a `&&` / `||` chain that one side of the change carries
/// and the other lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DroppedBooleanOperand {
    /// `&&` or `||`.
    pub(crate) operator: &'static str,
    /// The operand as written.
    pub(crate) operand: String,
}

impl DroppedBooleanOperand {
    /// The missing-evidence line for the owner. It states what ripr could
    /// show, not what is tested: a call the evaluator does not decide (a
    /// member of an object argument, a callback, a non-literal argument) may
    /// already pass a deciding input (#23806).
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let (kind, deciding) = if self.operator == "&&" {
            ("conjunct", "the other operands are true and it is false")
        } else {
            ("disjunct", "the other operands are false and it is true")
        };
        format!(
            "The change to `{owner}` only adds or drops the `{}` {kind} `{}`. Only an input on which it decides the result (for boolean operands, where {deciding}) gives the expression a different value in the two versions; an exact assertion on that value for any other input passes on both versions. ripr could not show that any related test input is such an input, and cannot tell whether a test already passes one. It evaluates only an owner call whose whole result a strong value assertion reads, with a literal argument for every parameter, on a returned expression that every call reaches and that the literal evaluator folds (for example literals, parameters, arithmetic, comparisons, conditionals, boolean operators over boolean values and some string and `Math` helpers); no other call is evaluated, and a case ripr does not evaluate is not credited. Check for a test that already asserts the result on a deciding input; if none does, add a case whose input makes `{}` decide the result.",
            self.operator, self.operand, self.operand
        )
    }
}

/// The `&&` / `||` operand one line carries and the other lacks: `a && b`
/// against `a`, `b && a` against `a`, `a || b` against `a`, in either
/// direction, at any position of a chain (`a && b && c` against `a && c`).
/// The operand must be one balanced operand with no top-level `&&`, `||`,
/// `??`, conditional, comma or assignment, and it must name something: a
/// literal operand is the same for every input. Anything else is `None`.
pub(crate) fn ts_dropped_boolean_operand(
    old_line: &str,
    new_line: &str,
) -> Option<DroppedBooleanOperand> {
    // #18980: `as T`, `satisfies T` and a non-null `!` have no runtime
    // effect, so `a && f(x)` against `f(x as string)` drops the conjunct
    // just as `a && f(x)` against `f(x)` does.
    let (old, new) = (
        ts_erase_type_only_syntax(old_line),
        ts_erase_type_only_syntax(new_line),
    );
    let (old, new) = (old.trim(), new.trim());
    let (long, short) = if old.chars().count() > new.chars().count() {
        (old, new)
    } else {
        (new, old)
    };
    let long_chars: Vec<char> = long.chars().collect();
    let short_chars: Vec<char> = short.chars().collect();
    let removed_len = long_chars.len() - short_chars.len();
    if removed_len == 0 {
        return None;
    }
    let prefix = long_chars
        .iter()
        .zip(&short_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = long_chars
        .iter()
        .rev()
        .zip(short_chars.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    // Every split `long = short[..at] + removed + short[at..]` is a candidate:
    // a dropped operand that shares text with its neighbour (`x > 0 && x < 10`
    // against `x < 10`, `user && user.admin` against `user.admin`) only lines
    // up with `&& operand` / `operand &&` at one of them, not at the greedy
    // longest prefix.
    let first = short_chars.len().saturating_sub(suffix);
    if first > prefix {
        return None;
    }
    let masked_long: Vec<char> = ts_mask_literals_and_comments(long).chars().collect();
    if masked_long.len() != long_chars.len() {
        return None;
    }
    (first..=prefix).find_map(|at| {
        let end = at + removed_len;
        let before: String = long_chars[..at].iter().collect();
        let removed: String = long_chars[at..end].iter().collect();
        let after: String = long_chars[end..].iter().collect();
        // The removed span must not cut a literal or comment: masking the
        // whole long line and the span alone must agree on the span's
        // characters.
        if masked_long[at..end].iter().collect::<String>()
            != ts_mask_literals_and_comments(&removed)
        {
            return None;
        }
        trailing_operand(&before, &removed, &after)
            .or_else(|| leading_operand(&before, &removed, &after))
            .filter(|found| names_something(&found.operand))
    })
}

/// #20744: a `&&` / `||` operand added to or dropped from a condition: the
/// test of an `if`, a `while` or a conditional.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConditionPart {
    operand: DroppedBooleanOperand,
    /// The new line holds the operand, the old one does not.
    added: bool,
}

impl ConditionPart {
    pub(crate) fn read(old_line: &str, new_line: &str) -> Option<Self> {
        let operand = ts_dropped_boolean_operand(old_line, new_line)?;
        let (old, new) = (
            ts_erase_type_only_syntax(old_line),
            ts_erase_type_only_syntax(new_line),
        );
        let added = new.trim().chars().count() > old.trim().chars().count();
        let line = if added { new.trim() } else { old.trim() };
        let masked = ts_mask_literals_and_comments(line);
        // Offsets are read in both texts, so they must line up.
        if masked.len() != line.len() {
            return None;
        }
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        let mut places = line
            .match_indices(operand.operand.as_str())
            .map(|(at, text)| (at, at + text.len()))
            .filter(|&(at, end)| {
                !line[..at].chars().next_back().is_some_and(word)
                    && !line[end..].chars().next().is_some_and(word)
            })
            .peekable();
        // `if (b || a) return c || b;`: which `b` the edit touched is not
        // read again here, so each one has to stand in a condition.
        (places.peek().is_some() && places.all(|(at, end)| condition_position(&masked, at, end)))
            .then_some(Self { operand, added })
    }

    /// Names the inputs on which the operand decides the condition. Whether a
    /// test already passes one is left open: the condition may read a value
    /// the function works out itself.
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let operand = &self.operand.operand;
        let edit = if self.added {
            format!("adds `{operand}` to a condition")
        } else {
            format!("drops `{operand}` from a condition")
        };
        let deciding = if self.operand.operator == "&&" {
            "it is false and every part joined to it with `&&` is true"
        } else {
            "it is true and every part joined to it with `||` is false"
        };
        format!(
            "The change to `{owner}` {edit}, so the two versions differ only for an input where `{operand}` decides the condition: {deciding}. ripr cannot tell whether a related test passes one. Check the existing tests first, and add such a case if none does."
        )
    }
}

/// #13726: a boolean condition the change replaces with `true` or `false`.
/// `typeof value === "string" ? value : JSON.stringify(value)` becoming
/// `true ? value : JSON.stringify(value)` changes behavior only for an input
/// on which the condition was the other value (a non-string `value`); an
/// exact assertion on any other input passes on both versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollapsedCondition {
    /// The condition one of the lines evaluates, as written.
    pub(crate) condition: String,
    /// The literal the other line holds in its place.
    pub(crate) literal: bool,
    /// `true` when the change goes the other way: the old line held the
    /// literal and the new line writes the condition (#18632 review).
    pub(crate) introduced: bool,
}

impl CollapsedCondition {
    /// The missing-evidence line for the owner.
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let (literal, other) = if self.literal {
            ("true", "false")
        } else {
            ("false", "true")
        };
        let replacement = if self.introduced {
            format!(
                "replaces `{literal}` with the condition `{}`",
                self.condition
            )
        } else {
            format!(
                "replaces the condition `{}` with `{literal}`",
                self.condition
            )
        };
        format!(
            "The change to `{owner}` {replacement}, so behavior can differ only for an input on which `{}` is {other}, and no related test is shown to pass one; an exact assertion on any other input passes on both versions. Add a case whose input makes `{}` {other} and whose expected result differs between the two branches. The credit is only read from owner calls with literal arguments on a returned expression the literal evaluator folds, so other cases are not credited.",
            self.condition, self.condition
        )
    }
}

/// The condition one line evaluates where the other holds a bare `true` or
/// `false`, in either direction: a conditional test (`c ? a : b`), the
/// parenthesized test of an `if` or `while`, or one operand of `&&`, `||`
/// or `!`. The condition must be one balanced operand that names something
/// (a literal is the same for every input), and neither span may cut a
/// literal or a comment. Anything else is `None`, so the rule stays off.
pub(crate) fn ts_collapsed_condition(old_line: &str, new_line: &str) -> Option<CollapsedCondition> {
    collapsed_condition_one_way(old_line.trim(), new_line.trim()).or_else(|| {
        collapsed_condition_one_way(new_line.trim(), old_line.trim()).map(|collapsed| {
            CollapsedCondition {
                introduced: true,
                ..collapsed
            }
        })
    })
}

/// `with_condition` holds the condition where `with_literal` holds the
/// literal.
fn collapsed_condition_one_way(
    with_condition: &str,
    with_literal: &str,
) -> Option<CollapsedCondition> {
    let masked_literal_line = super::classifier::ts_mask_keeping_byte_offsets(with_literal);
    let masked_condition_line = super::classifier::ts_mask_keeping_byte_offsets(with_condition);
    if masked_literal_line.len() != with_literal.len()
        || masked_condition_line.len() != with_condition.len()
    {
        return None;
    }
    let word = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
    for (literal_text, literal) in [("true", true), ("false", false)] {
        for (at, _) in masked_literal_line.match_indices(literal_text) {
            let end = at + literal_text.len();
            let before = &with_literal[..at];
            let after = &with_literal[end..];
            if before
                .chars()
                .next_back()
                .is_some_and(|c| word(c) || c == '.')
                || after.chars().next().is_some_and(word)
            {
                continue;
            }
            let Some(condition_end) = with_condition
                .len()
                .checked_sub(after.len())
                .filter(|condition_end| *condition_end > at)
            else {
                continue;
            };
            if !with_condition.starts_with(before)
                || !with_condition.ends_with(after)
                || !with_condition.is_char_boundary(condition_end)
            {
                continue;
            }
            let span = &with_condition[at..condition_end];
            // The span must not cut a literal or comment of its line.
            if masked_condition_line.get(at..condition_end)
                != Some(ts_mask_literals_and_comments(span).as_str())
            {
                continue;
            }
            let condition = span.trim();
            if !is_single_operand(condition)
                || !names_something(condition)
                || !side_effect_free(condition)
                || !condition_position(&masked_literal_line, at, end)
            {
                continue;
            }
            return Some(CollapsedCondition {
                condition: condition.to_string(),
                literal,
                introduced: false,
            });
        }
    }
    None
}

/// `true` when evaluating `condition` cannot change state the rest of the
/// expression reads: no `++` / `--`, no call (`next()`, `a.b()`, a tagged
/// template), no `new`, `await`, `yield` or `delete` (#18632 review).
/// `return ++n ? n : 0` becoming `return true ? n : 0` returns 2 before and
/// 1 after for `f(1)`, although the condition is truthy on both, so an exact
/// assertion tells the versions apart. Unlike `is_single_operand`, this
/// check looks inside groups. A getter with side effects is not detected.
fn side_effect_free(condition: &str) -> bool {
    let text = ts_mask_literals_and_comments(condition);
    if text.contains("++") || text.contains("--") {
        return false;
    }
    // Every assignment ends in `=`. Exclude equality, comparisons and
    // arrows, keeping shift assignments (`<<=`, `>>=`, `>>>=`) distinct
    // from `<=` and `>=` even inside nested groups (#18679).
    for (at, _) in text.match_indices('=') {
        let before = &text[..at];
        let after = &text[at + 1..];
        if before.ends_with(['=', '!']) || after.starts_with(['=', '>']) {
            continue;
        }
        if !before.ends_with(['<', '>']) || before.ends_with("<<") || before.ends_with(">>") {
            return false;
        }
    }
    let keyword = text
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .any(|word| matches!(word, "new" | "await" | "yield" | "delete"));
    if keyword {
        return false;
    }
    // A call may use the optional-call operator before the parentheses.
    !text.match_indices(['(', '`']).any(|(at, _)| {
        let before = text[..at].trim_end();
        before.ends_with("?.")
            || (before.chars().next_back().is_some_and(|previous| {
                crate::analysis::is_name_letter(previous)
                    || matches!(previous, '_' | '$' | ')' | ']' | '`')
            }) && !before
                .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
                .next_back()
                .is_some_and(|word| matches!(word, "typeof" | "void" | "in" | "of" | "instanceof")))
    })
}

/// `true` when the operand at `start..end` of `line` (literals and comments
/// masked) is evaluated only for its truth value: the test of a conditional,
/// of an `if` or a `while`, the operand of `!`, or an operand of an `&&` /
/// `||` chain (or a parenthesized group) that is itself in one of those
/// positions. A chain in a value position (`return name || fallback.label`)
/// returns the operand's value, not its truth, so replacing it with `true`
/// changes the result for any input where it is not exactly `true`; it is not
/// read (#18632 review).
fn condition_position(line: &str, start: usize, end: usize) -> bool {
    let (Some(before), Some(after)) = (line.get(..start), line.get(end..)) else {
        return false;
    };
    let head = before.trim_end();
    let rest = after.trim_start();
    // `c ? a : b`, not `c?.x` or `c ?? d`.
    let conditional_test = rest.starts_with('?')
        && !rest.starts_with("??")
        && !(rest.starts_with("?.") && !rest[2..].starts_with(|c: char| c.is_ascii_digit()));
    if conditional_test && opens_operand(before) {
        return true;
    }
    let statement_test = head.strip_suffix('(').is_some_and(|keyword| {
        let keyword = keyword.trim_end();
        ["if", "while"].iter().any(|name| {
            keyword.strip_suffix(name).is_some_and(|lead| {
                !lead.chars().next_back().is_some_and(|c| {
                    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
                })
            })
        })
    }) && rest.starts_with(')');
    if statement_test {
        return true;
    }
    if head.ends_with('!') && !head.ends_with("!!") && closes_operand(after) {
        return true;
    }
    // A parenthesized operand takes the position of its group.
    if head.ends_with('(') && rest.starts_with(')') {
        let open = head.len() - 1;
        let close = line.len() - rest.len() + 1;
        return condition_position(line, open, close);
    }
    let logical_before = head.ends_with("&&") || head.ends_with("||");
    let logical_after = rest.starts_with("&&") || rest.starts_with("||");
    if !(logical_before && closes_operand(after) || logical_after && opens_operand(before)) {
        return false;
    }
    let (chain_start, chain_end) = logical_chain_span(line, start, end);
    (chain_start < start || chain_end > end) && condition_position(line, chain_start, chain_end)
}

/// The span of the `&&` / `||` chain holding the operand at `start..end`:
/// outward at bracket depth zero until an unmatched bracket, a conditional
/// `?` or `:`, a `,` or `;`, an assignment or arrow, or an operand keyword
/// such as `return`. The span is trimmed of surrounding whitespace.
fn logical_chain_span(line: &str, start: usize, end: usize) -> (usize, usize) {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut chain_start = 0;
    let mut index = start;
    while index > 0 {
        let at = index - 1;
        let c = bytes[at];
        match c {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    chain_start = index;
                    break;
                }
                depth -= 1;
            }
            _ if depth > 0 => {}
            b'?' | b':' | b',' | b';' => {
                chain_start = index;
                break;
            }
            b'=' => {
                let previous = at.checked_sub(1).map(|p| bytes[p]);
                let next = bytes.get(at + 1).copied();
                let compares = matches!(previous, Some(b'=' | b'!' | b'<' | b'>'))
                    || matches!(next, Some(b'=' | b'>'));
                if !compares {
                    chain_start = index;
                    break;
                }
            }
            _ if !c.is_ascii_alphanumeric()
                && line.is_char_boundary(index)
                && ends_with_keyword(line[..index].trim_end()) =>
            {
                chain_start = index;
                break;
            }
            _ => {}
        }
        index = at;
    }
    let mut depth = 0usize;
    let mut chain_end = line.len();
    let mut index = end;
    while index < bytes.len() {
        let c = bytes[index];
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    chain_end = index;
                    break;
                }
                depth -= 1;
            }
            _ if depth > 0 => {}
            b'?' => {
                let dotted = bytes.get(index + 1) == Some(&b'.')
                    && !bytes.get(index + 2).is_some_and(u8::is_ascii_digit);
                if !dotted {
                    chain_end = index;
                    break;
                }
            }
            b':' | b',' | b';' => {
                chain_end = index;
                break;
            }
            _ => {}
        }
        index += 1;
    }
    while chain_start < start && bytes[chain_start].is_ascii_whitespace() {
        chain_start += 1;
    }
    while chain_end > end && bytes[chain_end - 1].is_ascii_whitespace() {
        chain_end -= 1;
    }
    // A leading keyword (`return a || b`) belongs outside the chain.
    let leading = &line[chain_start..start];
    for keyword in OPERAND_KEYWORDS {
        if let Some(rest) = leading.strip_prefix(keyword)
            && rest.starts_with(|c: char| c.is_whitespace())
        {
            chain_start += keyword.len();
            while chain_start < start && bytes[chain_start].is_ascii_whitespace() {
                chain_start += 1;
            }
            break;
        }
    }
    (chain_start, chain_end)
}

/// `left && operand` with ` && operand` removed.
fn trailing_operand(before: &str, removed: &str, after: &str) -> Option<DroppedBooleanOperand> {
    let rest = removed.trim_start();
    let operator = logical_operator(rest.get(..2)?)?;
    let operand = &rest[2..];
    if operand.starts_with(['=', '&', '|']) || !ends_operand(before) || !closes_operand(after) {
        return None;
    }
    // `a || b && c` against `a && c` regroups: `&&` binds tighter.
    if operator == "||" && after.trim_start().starts_with("&&") {
        return None;
    }
    is_single_operand(operand).then(|| DroppedBooleanOperand {
        operator,
        operand: operand.trim().to_string(),
    })
}

/// `operand && right` with `operand && ` removed.
fn leading_operand(before: &str, removed: &str, after: &str) -> Option<DroppedBooleanOperand> {
    let trimmed = removed.trim_end();
    let split = trimmed.len().checked_sub(2)?;
    let operator = logical_operator(trimmed.get(split..)?)?;
    let operand = &trimmed[..split];
    if operand.ends_with(['&', '|']) || !opens_operand(before) || !starts_operand(after) {
        return None;
    }
    // `x && a || b` against `x && b` regroups: `&&` binds tighter.
    if operator == "||" && before.trim_end().ends_with("&&") {
        return None;
    }
    is_single_operand(operand).then(|| DroppedBooleanOperand {
        operator,
        operand: operand.trim().to_string(),
    })
}

fn logical_operator(text: &str) -> Option<&'static str> {
    match text {
        "&&" => Some("&&"),
        "||" => Some("||"),
        _ => None,
    }
}

/// `true` when `operand` is one balanced operand of `&&` / `||`: nothing at
/// its top level binds looser than either operator, and no assignment or
/// arrow sits there.
fn is_single_operand(operand: &str) -> bool {
    let masked: Vec<char> = ts_mask_literals_and_comments(operand).chars().collect();
    if masked.iter().all(|c| c.is_whitespace()) {
        return false;
    }
    let mut depth = 0usize;
    for (index, &c) in masked.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|at| masked.get(at)).copied();
        let next = masked.get(index + 1).copied();
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
            }
            _ if depth > 0 => {}
            // `?.` chains a member; `?.5` is a conditional on a number.
            '?' if next == Some('.')
                && !masked
                    .get(index + 2)
                    .is_some_and(|after| after.is_ascii_digit()) => {}
            '?' | ':' | ',' | ';' => return false,
            '&' if next == Some('&') => return false,
            '|' if next == Some('|') => return false,
            // `==`, `===`, `!=`, `!==`, `<=` and `>=` compare; any other `=`
            // assigns or opens an arrow.
            '=' if !(matches!(previous, Some('=' | '!' | '<' | '>')) || next == Some('=')) => {
                return false;
            }
            _ => {}
        }
    }
    depth == 0
}

/// `true` when `operand` has an identifier outside its literals; the `x` of
/// `0x10` continues a number, and `true`, `false`, `null` and `undefined`
/// are literals.
pub(crate) fn names_something(operand: &str) -> bool {
    ts_mask_literals_and_comments(operand)
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .any(|word| {
            word.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
                && !matches!(word, "true" | "false" | "null" | "undefined")
        })
}

/// Keywords that can end the text before an operand without being one.
const OPERAND_KEYWORDS: [&str; 12] = [
    "return",
    "typeof",
    "void",
    "await",
    "yield",
    "case",
    "in",
    "of",
    "new",
    "delete",
    "throw",
    "instanceof",
];

fn ends_with_keyword(text: &str) -> bool {
    OPERAND_KEYWORDS.iter().any(|keyword| {
        text.strip_suffix(keyword).is_some_and(|head| {
            !head
                .chars()
                .next_back()
                .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
        })
    })
}

/// The text before a trailing operand ends with a complete operand.
fn ends_operand(before: &str) -> bool {
    let trimmed = before.trim_end();
    !ends_with_keyword(trimmed)
        && trimmed.chars().next_back().is_some_and(|c| {
            crate::analysis::is_name_letter(c)
                || matches!(c, '_' | '$' | ')' | ']' | '"' | '\'' | '`')
        })
}

/// The text after a trailing operand ends the operand: the line ends, a
/// bracket or delimiter closes, or an operator binding no tighter than `&&`
/// follows.
fn closes_operand(after: &str) -> bool {
    let rest = after.trim_start();
    if rest.starts_with("?.") && !rest[2..].starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    rest.is_empty()
        || rest.starts_with([';', ',', ')', ']', '}', '?', ':'])
        || rest.starts_with("&&")
        || rest.starts_with("||")
}

/// The text before a leading operand opens an operand position whose
/// operator binds no tighter than `&&`.
pub(crate) fn opens_operand(before: &str) -> bool {
    let trimmed = before.trim_end();
    if trimmed.is_empty()
        || trimmed.ends_with("&&")
        || trimmed.ends_with("||")
        || trimmed.ends_with("=>")
    {
        return true;
    }
    if trimmed.strip_suffix("return").is_some_and(|head| {
        !head
            .chars()
            .next_back()
            .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
    }) {
        return true;
    }
    let mut tail = trimmed.chars().rev();
    match (tail.next(), tail.next()) {
        (Some('(' | '[' | ',' | '{' | '?' | ':'), _) => true,
        // A lone `=` assigns; `==`, `!=`, `<=`, `>=` compare and bind tighter.
        (Some('='), previous) => !matches!(previous, Some('=' | '!' | '<' | '>')),
        _ => false,
    }
}

/// The text after a leading operand starts an operand.
fn starts_operand(after: &str) -> bool {
    after.trim_start().chars().next().is_some_and(|c| {
        c.is_alphanumeric()
            || matches!(
                c,
                '_' | '$' | '(' | '[' | '"' | '\'' | '`' | '!' | '-' | '+' | '~'
            )
    })
}

/// `true` when the owner is an arrow whose body is one expression
/// (`(p) => a && b`), so its returned expression runs on every call. The
/// first arrow outside every bracket decides; a `function` or method body
/// encloses any arrow it holds, so it never matches.
pub(crate) fn ts_owner_is_expression_bodied_arrow(owner_source: &str) -> bool {
    let masked: Vec<char> = ts_mask_literals_and_comments(owner_source)
        .chars()
        .collect();
    let mut depth = 0usize;
    for (index, &c) in masked.iter().enumerate() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 && masked.get(index + 1) == Some(&'>') => {
                return masked[index + 2..]
                    .iter()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|&c| c != '{');
            }
            _ => {}
        }
    }
    false
}

/// `line` with its type-only syntax erased (#18980): `x as T`,
/// `x as const`, `x satisfies T` and the non-null `x!` read as `x`. The
/// erased type is an identifier path with optional balanced `<...>`
/// arguments and `[]` suffixes, joined by single `|` / `&`; `!=`, `!==` and a
/// prefix `!x` are never touched. When a type after `as` / `satisfies` is not
/// that shape, or the text after it does not continue an expression, the
/// line is returned unchanged. An angle cast `<T>x` is not erased: it reads
/// the same as a comparison on one line.
pub(crate) fn ts_erase_type_only_syntax(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let masked: Vec<char> = ts_mask_literals_and_comments(line).chars().collect();
    if masked.len() != chars.len() {
        return line.to_string();
    }
    let mut erased = vec![false; chars.len()];
    let mut index = 0;
    while index < masked.len() {
        let c = masked[index];
        if c == '!' {
            if postfix_non_null(&masked, index) {
                erased[index] = true;
            }
            index += 1;
            continue;
        }
        if !is_ident_char(c) {
            index += 1;
            continue;
        }
        let start = index;
        while index < masked.len() && is_ident_char(masked[index]) {
            index += 1;
        }
        let word: String = masked[start..index].iter().collect();
        if !matches!(word.as_str(), "as" | "satisfies")
            || start == 0
            || !masked[start - 1].is_whitespace()
            || !masked.get(index).is_some_and(|c| c.is_whitespace())
            || !operand_ends_before(&masked, start)
        {
            continue;
        }
        let Some(end) = type_end(&masked, index) else {
            return line.to_string();
        };
        // Erase the keyword, the type and the whitespace before the keyword.
        let mut from = start;
        while from > 0 && masked[from - 1].is_whitespace() {
            from -= 1;
        }
        for slot in &mut erased[from..end] {
            *slot = true;
        }
        index = end;
    }
    chars
        .iter()
        .zip(&erased)
        .filter(|(_, erased)| !**erased)
        .map(|(c, _)| *c)
        .collect()
}

fn is_ident_char(c: char) -> bool {
    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')
}

/// The identifier (or keyword) that ends at `end` in `masked`.
fn word_ending_at(masked: &[char], end: usize) -> String {
    let mut start = end;
    while start > 0 && is_ident_char(masked[start - 1]) {
        start -= 1;
    }
    masked[start..end].iter().collect()
}

/// The text before `at` (after trailing whitespace) ends an operand that a
/// postfix type operator may follow: an identifier that is not a keyword, or
/// a closing bracket.
fn operand_ends_before(masked: &[char], at: usize) -> bool {
    let mut end = at;
    while end > 0 && masked[end - 1].is_whitespace() {
        end -= 1;
    }
    let Some(&last) = end.checked_sub(1).and_then(|before| masked.get(before)) else {
        return false;
    };
    if matches!(last, ')' | ']' | '"' | '\'' | '`') {
        return true;
    }
    if !is_ident_char(last) {
        return false;
    }
    let word = word_ending_at(masked, end);
    !word.starts_with(|c: char| c.is_ascii_digit()) && !OPERAND_KEYWORDS.contains(&word.as_str())
}

/// `masked[at]` is `!` written directly after an operand and not the start
/// of `!=` / `!==`.
fn postfix_non_null(masked: &[char], at: usize) -> bool {
    // `if (a)!b` negates `b`; `f()!.x` and `f()!;` assert.
    let negates_after_paren =
        masked[..at].last() == Some(&')') && masked.get(at + 1).is_some_and(|&c| is_ident_char(c));
    at > 0
        && !masked[at - 1].is_whitespace()
        && !matches!(masked[at - 1], '"' | '\'' | '`')
        && masked.get(at + 1) != Some(&'=')
        && !negates_after_paren
        && operand_ends_before(masked, at)
}

/// The end of the type that starts after `from`, followed by text that
/// continues an expression; `None` when it is not the simple type shape.
fn type_end(masked: &[char], from: usize) -> Option<usize> {
    let skip_ws = |mut at: usize| {
        while masked.get(at).is_some_and(|c| c.is_whitespace()) {
            at += 1;
        }
        at
    };
    let mut at = skip_ws(from);
    loop {
        // One identifier path: `string`, `const`, `ns.Type`.
        let start = at;
        while masked
            .get(at)
            .is_some_and(|&c| is_ident_char(c) || c == '.')
        {
            at += 1;
        }
        if at == start || masked[start].is_ascii_digit() || masked[start] == '.' {
            return None;
        }
        if masked.get(at) == Some(&'<') {
            let mut depth = 0usize;
            loop {
                match masked.get(at)? {
                    '<' => depth += 1,
                    '>' => {
                        depth -= 1;
                        if depth == 0 {
                            at += 1;
                            break;
                        }
                    }
                    c if is_ident_char(*c) || matches!(c, '.' | ',' | ' ' | '[' | ']' | '|') => {}
                    _ => return None,
                }
                at += 1;
            }
        }
        while masked.get(at) == Some(&'[') && masked.get(at + 1) == Some(&']') {
            at += 2;
        }
        let next = skip_ws(at);
        let joins = |op: char| {
            masked.get(next) == Some(&op)
                && masked.get(next + 1) != Some(&op)
                && masked.get(next + 1) != Some(&'=')
        };
        if joins('|') || joins('&') {
            at = skip_ws(next + 1);
            continue;
        }
        // The type must be followed by something that ends or continues an
        // expression, never by more of a type or an operand.
        return match masked.get(next) {
            None => Some(at),
            Some(c) if is_ident_char(*c) || matches!(c, '(' | '[' | '.' | '<' | '{') => {
                // `x as T as U` chains; `in`/`instanceof` etc. are not types.
                let word = word_ending_at(masked, {
                    let mut end = next;
                    while masked.get(end).is_some_and(|c| is_ident_char(*c)) {
                        end += 1;
                    }
                    end
                });
                matches!(word.as_str(), "as" | "satisfies").then_some(at)
            }
            Some(_) => Some(at),
        };
    }
}

#[cfg(test)]
#[path = "dropped_operand_guard/tests.rs"]
mod tests;
