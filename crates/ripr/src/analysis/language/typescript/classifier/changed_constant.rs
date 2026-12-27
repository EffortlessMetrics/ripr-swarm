//! A changed predicate whose edit replaces only the constant of one
//! comparison (`x > 5` to `x > 4`, `op === "replace"` to `op === "add"`,
//! #18978).
//!
//! The new line alone names the new constant as the boundary (`x == 4`), but
//! the old and new code agree there: the inputs that tell them apart lie
//! between the two constants (`x == 5`). This module derives the
//! discriminating input from both lines, or reports that none can be
//! derived so the boundary is withheld rather than named wrongly.

use super::*;

/// Evidence prefix of [`TsChangedConstant::strictness_evidence`].
const TYPESCRIPT_BOUNDARY_STRICTNESS_PREFIX: &str = "typescript_boundary_strictness: ";

/// How a constant-only comparison edit changes the boundary the classifier
/// reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TsChangedConstant {
    /// A discriminating input is known.
    Discriminated {
        /// The `left == right` text that names a discriminating input, fed
        /// to the boundary readers in place of the new comparison.
        boundary_text: String,
        /// Every literal an owner-call argument may carry to witness the
        /// change: one end of the range for an ordering comparison, the old
        /// and the new value for an equality.
        witness_literals: Vec<String>,
        /// The single integer input that discriminates, when the range
        /// holds exactly one, for the module boundary-input fact. `None`
        /// drops the fact: a range or a two-valued equality has no single
        /// boundary input, and a fact naming one would read a test at
        /// another discriminating input as off the boundary.
        fact_value: Option<i64>,
        /// The edit only makes the equality strict or loose (#20481), so the
        /// written constant is no witness and `witness_literals` are the
        /// only plain inputs that are.
        strictness: bool,
    },
    /// The constant changed but no discriminating input can be named (a
    /// non-numeric ordering constant, a signed or computed literal form the
    /// reader does not order). The boundary is withheld.
    Underived,
}

impl TsChangedConstant {
    /// The boundary text the readers use: the discriminating comparison,
    /// or empty (no boundary) when none was derived.
    pub(crate) fn boundary_text(&self) -> &str {
        match self {
            Self::Discriminated { boundary_text, .. } => boundary_text,
            Self::Underived => "",
        }
    }

    pub(crate) fn witness_literals(&self) -> Option<&[String]> {
        match self {
            Self::Discriminated {
                witness_literals, ..
            } => Some(witness_literals),
            Self::Underived => None,
        }
    }

    /// The edit without the inputs the owner's own signature rules out: for
    /// `n: number`, `n == 0` to `n === 0` decides alike on every number, so
    /// asking for `"0"` would ask for a call the compiler rejects (#20481).
    /// `null` and `undefined` stay, because only `strictNullChecks` keeps
    /// them out of `n`, and that setting is not read here.
    pub(crate) fn within_declared_type(self, owner: &TypeScriptOwner) -> Self {
        let Self::Discriminated {
            boundary_text,
            mut witness_literals,
            fact_value,
            strictness,
        } = self
        else {
            return Self::Underived;
        };
        let Some((subject, named)) = boundary_text.split_once(" == ") else {
            return Self::Underived;
        };
        // A default replaces `undefined` before the comparison runs.
        if strictness && named == "undefined" && parameter_has_default(owner, subject) {
            return Self::Underived;
        }
        let Some(kinds) = declared_primitive_kinds(owner, subject) else {
            return Self::Discriminated {
                boundary_text,
                witness_literals,
                fact_value,
                strictness,
            };
        };
        let admitted =
            |literal: &str| literal_kind(literal).is_none_or(|kind| kinds.contains(&kind));
        witness_literals.retain(|literal| admitted(literal));
        let named = if admitted(named) {
            Some(named.to_string())
        } else {
            witness_literals.first().cloned()
        };
        match named {
            Some(named) => Self::Discriminated {
                boundary_text: format!("{subject} == {named}"),
                witness_literals,
                fact_value,
                strictness,
            },
            None => Self::Underived,
        }
    }

    /// The evidence line that names the only plain inputs that tell a strict
    /// from a loose comparison, with the owner parameter that takes them when
    /// the comparison reads one. The repair-packet projection refuses to
    /// repeat a call that passes none of them.
    pub(crate) fn strictness_evidence(&self, owner: &TypeScriptOwner) -> Option<String> {
        let Self::Discriminated {
            boundary_text,
            witness_literals,
            strictness: true,
            ..
        } = self
        else {
            return None;
        };
        let (subject, _) = boundary_text.split_once(" == ")?;
        let position = owner.params.iter().position(|param| param == subject);
        let index = position.map_or("none".to_string(), |index| index.to_string());
        Some(format!(
            "{TYPESCRIPT_BOUNDARY_STRICTNESS_PREFIX}index={index};inputs={}",
            witness_literals.join(" ")
        ))
    }

    /// The module boundary-input fact for this edit: the fact re-pointed at
    /// the single discriminating integer, or dropped.
    pub(crate) fn adjust_fact(
        &self,
        fact: TypeScriptBoundaryFact,
    ) -> Option<TypeScriptBoundaryFact> {
        let Self::Discriminated {
            fact_value: Some(value),
            witness_literals,
            ..
        } = self
        else {
            return None;
        };
        match fact {
            TypeScriptBoundaryFact::Input(mut input) => {
                input.operand = witness_literals.first()?.clone();
                input.value = *value;
                Some(TypeScriptBoundaryFact::Input(input))
            }
            TypeScriptBoundaryFact::Parameters(_) => None,
        }
    }
}

/// The constant-only change of the changed comparison, read from the old
/// and the new line. `None` when the edit is anything else: a different
/// operator, a changed non-constant side, a non-literal side, or no old line.
pub(crate) fn typescript_changed_constant(
    file: &Path,
    family: &ProbeFamily,
    old_line: Option<&str>,
    new_line: &str,
    new_text: &str,
) -> Option<TsChangedConstant> {
    if *family != ProbeFamily::Predicate {
        return None;
    }
    let old_line = old_line?;
    // `new_text` is the caller's `typescript_changed_boundary_text` of this
    // edit; reusing it keeps the parse budget (#17484) to one extra
    // selection per predicate, for the old side.
    let old_text = typescript_changed_boundary_text(file, family, Some(new_line), old_line);
    let (Some(new), Some(old)) = (
        comparison_operands(new_text),
        comparison_operands(&old_text),
    ) else {
        // The changed-comparison selection refused the edit (a second token
        // changed too, or the changed token is one it does not select). Read
        // the whole lines only to withhold: a constant change found here is
        // never named, since the selection could not confirm it is the only
        // edit to the boundary.
        let new = comparison_operands(new_line)?;
        let old = comparison_operands(old_line)?;
        return changed_constant_between(old, new).map(|_| TsChangedConstant::Underived);
    };
    if let Some(change) = strictness_change(&old, &new, new_line) {
        // The operator must be the only edit of the line, as for a constant.
        return Some(if only_constant_differs(old_line, new_line, old.1, new.1) {
            change
        } else {
            TsChangedConstant::Underived
        });
    }
    let (change, old_constant, new_constant) = changed_constant_between(old, new)?;
    // The rest of the line must be unchanged: `if (x > 5) return true;` to
    // `if (x > 4) return false;` also changes the arm, so the input between
    // the constants need not discriminate. Withhold rather than name it.
    if only_constant_differs(old_line, new_line, &old_constant, &new_constant) {
        Some(without_clause_witnesses(change, new_line))
    } else {
        Some(TsChangedConstant::Underived)
    }
}

/// An edit that only makes an equality strict or loose (`x == null` to
/// `x === null`, #20481). Both versions agree at the written constant: only a
/// value that is loosely but not strictly equal to it tells them apart.
/// `None` when the operators or operands differ in any other way.
fn strictness_change(
    old: &(String, &'static str, String),
    new: &(String, &'static str, String),
    line: &str,
) -> Option<TsChangedConstant> {
    let strictness_only = matches!(
        (old.1, new.1),
        ("==", "===") | ("===", "==") | ("!=", "!==") | ("!==", "!=")
    );
    if !strictness_only || old.0 != new.0 || old.2 != new.2 {
        return None;
    }
    let (subject, constant) = match (is_constant_literal(&new.0), is_constant_literal(&new.2)) {
        (false, true) => (&new.0, &new.2),
        (true, false) => (&new.2, &new.0),
        // Two values the test supplies, or two constants: no single input.
        _ => return Some(TsChangedConstant::Underived),
    };
    let mut witness_literals = loosely_equal_values(constant);
    // Another clause that compares the same value with the input
    // (`x === null || x == undefined`) answers for it on both versions.
    witness_literals.retain(|input| !line_compares(line, subject, input));
    // An array or string length is always a number.
    if subject.ends_with(".length") {
        return Some(TsChangedConstant::Underived);
    }
    Some(match witness_literals.first() {
        Some(first) => TsChangedConstant::Discriminated {
            boundary_text: format!("{subject} == {first}"),
            witness_literals,
            fact_value: None,
            strictness: true,
        },
        None => TsChangedConstant::Underived,
    })
}

/// Whether `line` compares exactly `subject` with `input` for equality, in
/// either order and with either quote.
fn line_compares(line: &str, subject: &str, input: &str) -> bool {
    let squash = |text: &str| -> String {
        text.split_whitespace()
            .collect::<String>()
            .replace('\'', "\"")
    };
    let (line, subject) = (squash(line), squash(subject));
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    ["===", "!==", "==", "!="].iter().any(|operator| {
        [
            format!("{subject}{operator}{input}"),
            format!("{input}{operator}{subject}"),
        ]
        .iter()
        .any(|clause| {
            line.match_indices(clause.as_str()).any(|(at, _)| {
                !line[..at].ends_with(part) && !line[at + clause.len()..].starts_with(part)
            })
        })
    })
}

/// Whether the owner's signature gives parameter `name` a default.
fn parameter_has_default(owner: &TypeScriptOwner, name: &str) -> bool {
    owner
        .params
        .iter()
        .position(|param| param == name)
        .zip(owner.source_text.as_deref())
        .and_then(|(index, source)| {
            super::guard_entry_guard::parameter_defaults(source, &owner.params)?
                .get(index)
                .copied()
        })
        .unwrap_or(false)
}

/// The primitive kinds the owner's signature declares for parameter `name`,
/// or `None` when it declares none or names a type this reader does not know.
fn declared_primitive_kinds(owner: &TypeScriptOwner, name: &str) -> Option<Vec<&'static str>> {
    let index = owner.params.iter().position(|param| param == name)?;
    let source = owner.source_text.as_deref()?;
    let annotation = super::guard_entry_guard::parameter_annotations(source, &owner.params)?
        .into_iter()
        .nth(index)??;
    let mut kinds = Vec::new();
    for word in annotation.split('|') {
        kinds.push(match word.trim() {
            "number" => "number",
            "string" => "string",
            "boolean" => "boolean",
            "null" | "undefined" => continue,
            _ => return None,
        });
    }
    (!kinds.is_empty()).then_some(kinds)
}

/// The primitive kind of a plain literal; `None` for `null`, `undefined` and
/// any spelling that is not one of the three kinds.
fn literal_kind(literal: &str) -> Option<&'static str> {
    if matches!(literal, "true" | "false") {
        Some("boolean")
    } else if literal.starts_with(['"', '\'', '`']) {
        Some("string")
    } else if ordered_number(literal).is_some() {
        Some("number")
    } else {
        None
    }
}

/// The plain literals that `==` but not `===` equates with `constant`, the
/// clearest one first. Empty when only an object would do (`"a"`), or for a
/// spelling this reader does not convert.
fn loosely_equal_values(constant: &str) -> Vec<String> {
    let constant = constant.trim();
    let values: &[&str] = match constant {
        "null" => &["undefined"],
        "undefined" => &["null"],
        "true" => &["1", "\"1\""],
        "false" => &["0", "\"\"", "\"0\""],
        "0" => &["\"0\"", "\"\"", "false"],
        "1" => &["\"1\"", "true"],
        "\"\"" | "''" => &["0", "false"],
        "\"0\"" | "'0'" => &["0", "false"],
        "\"1\"" | "'1'" => &["1", "true"],
        _ => {
            let quoted = ['"', '\''].iter().find_map(|quote| {
                constant
                    .strip_prefix(*quote)
                    .and_then(|rest| rest.strip_suffix(*quote))
            });
            // `7` and `"7"`; `07`, `7.0` and `7_0` convert in ways not read here.
            let digits = quoted.unwrap_or(constant);
            let canonical = plain_integer(digits)
                .filter(|value| is_safe_number_integer(*value))
                .is_some_and(|value| value.to_string() == digits);
            return match (canonical, quoted) {
                (true, Some(digits)) => vec![digits.to_string()],
                (true, None) => vec![format!("\"{digits}\"")],
                (false, _) => Vec::new(),
            };
        }
    };
    values.iter().map(|value| value.to_string()).collect()
}

/// In a larger condition (`x > 4 && enabled`) another clause can keep both
/// versions' answers equal at the input between the constants, and a call's
/// other arguments are not read here (#19510). The clause's boundary is still
/// named, but no call input witnesses it and no module fact is kept.
fn without_clause_witnesses(change: TsChangedConstant, line: &str) -> TsChangedConstant {
    match change {
        TsChangedConstant::Discriminated { boundary_text, .. }
            if ["&&", "||", "??"]
                .iter()
                .any(|operator| line.contains(operator)) =>
        {
            TsChangedConstant::Discriminated {
                boundary_text,
                witness_literals: Vec::new(),
                fact_value: None,
                strictness: false,
            }
        }
        change => change,
    }
}

/// `true` when replacing one occurrence of `old_constant` in `old_line` by
/// `new_constant` yields `new_line` (trailing whitespace aside).
fn only_constant_differs(
    old_line: &str,
    new_line: &str,
    old_constant: &str,
    new_constant: &str,
) -> bool {
    let (old_line, new_line) = (old_line.trim_end(), new_line.trim_end());
    old_line.match_indices(old_constant).any(|(start, _)| {
        let end = start + old_constant.len();
        old_line.get(..start).is_some_and(|before| {
            old_line.get(end..).is_some_and(|after| {
                new_line.len() == before.len() + new_constant.len() + after.len()
                    && new_line.starts_with(before)
                    && new_line.ends_with(after)
                    && new_line.get(before.len()..new_line.len() - after.len())
                        == Some(new_constant)
            })
        })
    })
}

/// `(left, operator, right)` of a plain, non-nullish comparison.
fn comparison_operands(text: &str) -> Option<(String, &'static str, String)> {
    match typescript_boundary_comparison_parts(text)? {
        TsBoundaryComparison::Operands {
            left,
            operator,
            right,
            nullish: false,
        } => Some((left, operator, right)),
        _ => None,
    }
}

/// The change and its old and new constant texts.
fn changed_constant_between(
    old: (String, &'static str, String),
    new: (String, &'static str, String),
) -> Option<(TsChangedConstant, String, String)> {
    let (old_left, _, old_right) = &old;
    let (new_left, _, new_right) = &new;
    let (old_constant, new_constant) = if old_left == new_left {
        (old_right.clone(), new_right.clone())
    } else {
        (old_left.clone(), new_left.clone())
    };
    let change = changed_constant_kind(old, new)?;
    Some((change, old_constant, new_constant))
}

fn changed_constant_kind(
    old: (String, &'static str, String),
    new: (String, &'static str, String),
) -> Option<TsChangedConstant> {
    let (old_left, old_operator, old_right) = old;
    let (new_left, new_operator, new_right) = new;
    if old_operator != new_operator {
        return None;
    }
    // Exactly one side changed, the changed side is a literal on both
    // lines, and the kept side is not.
    let (subject, old_constant, new_constant, constant_on_left) =
        if old_left == new_left && old_right != new_right {
            (new_left, old_right, new_right, false)
        } else if old_right == new_right && old_left != new_left {
            (new_right, old_left, new_left, true)
        } else {
            return None;
        };
    if !is_constant_literal(&old_constant)
        || !is_constant_literal(&new_constant)
        || is_constant_literal(&subject)
    {
        return None;
    }
    // Loose equality coerces (`x == 0` and `x == false` decide alike):
    // only two numbers or two strings keep their written values apart.
    if matches!(new_operator, "==" | "!=") && !same_uncoerced_kind(&old_constant, &new_constant) {
        return Some(TsChangedConstant::Underived);
    }
    if matches!(new_operator, "===" | "!==" | "==" | "!=") {
        // Equality: the old and the new value each take one comparison one
        // way and the other the other way.
        return Some(TsChangedConstant::Discriminated {
            boundary_text: format!("{subject} == {new_constant}"),
            witness_literals: vec![new_constant, old_constant],
            fact_value: None,
            strictness: false,
        });
    }
    let (Some(old_value), Some(new_value)) =
        (ordered_number(&old_constant), ordered_number(&new_constant))
    else {
        return Some(TsChangedConstant::Underived);
    };
    // The call-input reader matches unsigned decimal literals only, so a
    // negative end could never be witnessed: a test at it would read as
    // missing it. Withhold rather than ask for an input the test has.
    if [&old_constant, &new_constant]
        .iter()
        .any(|constant| constant.trim_start().starts_with('-'))
    {
        return Some(TsChangedConstant::Underived);
    }
    // Read `c < x` as `x > c`.
    let operator = if constant_on_left {
        match new_operator {
            "<" => ">",
            "<=" => ">=",
            ">" => "<",
            ">=" => "<=",
            _ => return None,
        }
    } else {
        new_operator
    };
    // `x > c` and `x <= c` change their answer on `(min, max]`; `x >= c`
    // and `x < c` on `[min, max)`. The included end is a discriminating
    // input, and it is always one of the two constants.
    let take_larger = matches!(operator, ">" | "<=");
    // Two spellings of one value (`5` and `5.0`) change no answer.
    let old_is_end = match old_value.partial_cmp(&new_value) {
        Some(std::cmp::Ordering::Greater) => take_larger,
        Some(std::cmp::Ordering::Less) => !take_larger,
        _ => return Some(TsChangedConstant::Underived),
    };
    let end = if old_is_end {
        old_constant.clone()
    } else {
        new_constant.clone()
    };
    // The module fact takes one integer input: only a range of exactly one
    // integer has it.
    let fact_value = match (plain_integer(&old_constant), plain_integer(&new_constant)) {
        (Some(old), Some(new)) if old.abs_diff(new) == 1 => {
            Some(if old_is_end { old } else { new }).filter(|value| is_safe_number_integer(*value))
        }
        _ => None,
    };
    Some(TsChangedConstant::Discriminated {
        boundary_text: format!("{subject} == {end}"),
        witness_literals: vec![end],
        fact_value,
        strictness: false,
    })
}

/// `true` when both constants are plain decimal numbers or both are quoted
/// strings, so loose equality compares them without coercion.
fn same_uncoerced_kind(old_constant: &str, new_constant: &str) -> bool {
    let quoted = |operand: &str| {
        let operand = operand.trim();
        operand.len() >= 2
            && ['"', '\'']
                .iter()
                .any(|quote| operand.starts_with(*quote) && operand.ends_with(*quote))
    };
    (ordered_number(old_constant).is_some() && ordered_number(new_constant).is_some())
        || (quoted(old_constant) && quoted(new_constant))
}

/// A literal token the comparison treats as a constant: a number (signed or
/// not), a quoted string, a boolean, `null` or `undefined`.
fn is_constant_literal(operand: &str) -> bool {
    let operand = operand.trim();
    ordered_number(operand).is_some()
        || is_number_literal_form(operand)
        || matches!(operand, "true" | "false" | "null" | "undefined")
        || (operand.len() >= 2
            && ['"', '\'', '`']
                .iter()
                .any(|quote| operand.starts_with(*quote) && operand.ends_with(*quote)))
}

/// Any number literal spelling, optionally negated: an identifier never
/// starts with a digit, so a leading digit (or `.digit`) is a number. Hex,
/// octal, binary, exponent and bigint forms are constants the reader does
/// not order, so their change withholds the boundary.
fn is_number_literal_form(operand: &str) -> bool {
    let digits = operand.strip_prefix('-').map_or(operand, str::trim_start);
    let digits = digits.strip_prefix('.').unwrap_or(digits);
    digits.starts_with(|ch: char| ch.is_ascii_digit())
        && digits
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '+' | '-'))
}

/// An unsigned decimal integer literal (`5`, `1_000`) as its value.
fn plain_integer(operand: &str) -> Option<i64> {
    let digits = operand.trim().replace('_', "");
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// A plain decimal number literal, optionally negated, as a value that
/// orders. Hex, exponent and bigint forms are not ordered here.
fn ordered_number(operand: &str) -> Option<f64> {
    let operand = operand.trim();
    let (negative, digits) = match operand.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, operand),
    };
    let digits = digits.replace('_', "");
    if digits.is_empty()
        || !digits.starts_with(|ch: char| ch.is_ascii_digit())
        || !digits.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        || digits.matches('.').count() > 1
    {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod boundary_tests;
#[cfg(test)]
mod tests;

/// `true` when the argument at `base`'s parameter position is a plain array
/// literal whose element count is the boundary literal (#18978).
pub(super) fn array_argument_pins_length(
    owner: &TypeScriptOwner,
    base: &str,
    arguments: &[String],
    literal: &str,
) -> bool {
    let Some(value) = numeric_literal_value(literal) else {
        return false;
    };
    owner
        .params
        .iter()
        .position(|name| name == base)
        .and_then(|index| arguments.get(index))
        .and_then(|argument| array_literal_length(argument))
        .is_some_and(|length| length.to_string() == value)
}

/// The element count of a plain array literal argument (`[]`, `["", "a"]`),
/// read for a `.length` boundary (#18978). A spread, a hole, a comment or
/// any text after the closing bracket (`[a][0]`) reads no count.
fn array_literal_length(argument: &str) -> Option<usize> {
    let body = argument.trim().strip_prefix('[')?.strip_suffix(']')?;
    // A comment or a regular expression (`[/a,b/]`) can hold a comma the
    // element split would count.
    if body.contains('/') {
        return None;
    }
    // The opening bracket must close at the end: the body never closes more
    // brackets than it opens outside quotes.
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in body.chars() {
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
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    if body.trim().is_empty() {
        return Some(0);
    }
    // A trailing comma adds no element; any other empty piece is a hole.
    let trimmed = body.trim_end();
    let trimmed = trimmed.strip_suffix(',').unwrap_or(trimmed);
    if trimmed.trim_end().ends_with(',') {
        return None;
    }
    let pieces = split_top_level_arguments(trimmed);
    if pieces
        .iter()
        .any(|piece| piece.is_empty() || piece.starts_with("..."))
    {
        return None;
    }
    Some(pieces.len())
}
