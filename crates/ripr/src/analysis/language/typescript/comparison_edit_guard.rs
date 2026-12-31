//! RIPR-SPEC-0246 rule 11: an edit to a ternary condition's comparison needs a
//! tested input the two comparisons treat differently.
//!
//! `return \`${n} item${n === 1 ? "" : "s"}\`` becoming `n <= 1` changes the
//! result only for the values where `n === 1` and `n <= 1` disagree (`0` and
//! below). A pair of exact assertions on `plural(1)` and `plural(3)` passes on
//! both versions, however exact the matcher is. So an `exposed` ladder result
//! whose change only swaps the operator or literal of one ternary comparison
//! condition (the `param OP number ?` shape) keeps its credit unless some
//! observed owner call passes a value
//! where the two comparisons differ, or some call cannot be read.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    fn holds(self, value: f64, literal: f64) -> bool {
        use std::cmp::Ordering;
        let order = value.partial_cmp(&literal);
        match self {
            Self::Equal => order == Some(Ordering::Equal),
            Self::NotEqual => order != Some(Ordering::Equal),
            Self::Less => order == Some(Ordering::Less),
            Self::LessOrEqual => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            Self::Greater => order == Some(Ordering::Greater),
            Self::GreaterOrEqual => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        }
    }

    /// The comparison that reads the same with its sides swapped.
    fn mirrored(self) -> Self {
        match self {
            Self::Equal | Self::NotEqual => self,
            Self::Less => Self::Greater,
            Self::LessOrEqual => Self::GreaterOrEqual,
            Self::Greater => Self::Less,
            Self::GreaterOrEqual => Self::LessOrEqual,
        }
    }
}

/// One side of a comparison: a plain number, or a name that a tested call or
/// the owner's module gives a number.
#[derive(Clone, Debug, PartialEq)]
enum Side {
    Number(f64),
    Name(String),
}

impl Side {
    fn name(&self) -> Option<&str> {
        match self {
            Self::Number(_) => None,
            Self::Name(name) => Some(name),
        }
    }

    fn value(&self, value_of: &impl Fn(&str) -> Option<f64>) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            Self::Name(name) => value_of(name),
        }
    }
}

/// `left <op> right` as written, with a name on at least one side.
#[derive(Clone, Debug, PartialEq)]
struct Condition {
    left: Side,
    comparison: Comparison,
    right: Side,
}

impl Condition {
    /// The name the comparison is about: its left name, else its right one.
    fn subject(&self) -> Option<&str> {
        self.left.name().or_else(|| self.right.name())
    }

    /// The comparison's result when `value_of` gives each name its number.
    /// `None` when a name has no finite number.
    fn holds(&self, value_of: &impl Fn(&str) -> Option<f64>) -> Option<bool> {
        let left = self.left.value(value_of).filter(|v| v.is_finite())?;
        let right = self.right.value(value_of).filter(|v| v.is_finite())?;
        Some(self.comparison.holds(left, right))
    }

    /// Whether the two conditions are one comparison, written alike or with
    /// its sides swapped (`age >= 18`, `18 <= age`), once `constant` has given
    /// each name it knows its number. No input tells such a pair apart.
    fn restates(&self, other: &Self, constant: &impl Fn(&str) -> Option<f64>) -> bool {
        let known = |side: &Side| match side.value(constant) {
            Some(number) => Side::Number(number),
            None => side.clone(),
        };
        let own = (known(&self.left), self.comparison, known(&self.right));
        let (left, right) = (known(&other.left), known(&other.right));
        own == (left.clone(), other.comparison, right.clone())
            || own == (right, other.comparison.mirrored(), left)
    }
}

/// One changed ternary-condition comparison on a changed line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComparisonEdit {
    /// The name both comparisons are about.
    pub(crate) parameter: String,
    /// The old and new comparison as written (`n === 1`, `n <= 1`).
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    old: Condition,
    new: Condition,
    /// Read as a whole operand (#17885) rather than a ternary condition.
    operand: bool,
}

/// What the observed owner calls show about a [`ComparisonEdit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComparisonWitness {
    /// Some observed call passes a value the two comparisons treat
    /// differently, or some call or relation cannot be read.
    Discriminates,
    /// Every observed call passes a value both comparisons treat alike.
    SameOutcome,
}

/// For each character of `line`, whether it is code: outside string literals,
/// template text and a trailing `//` comment, but inside a template's `${}`.
fn code_mask(line: &[char]) -> Vec<bool> {
    #[derive(Clone, Copy)]
    enum Mode {
        Code { depth: usize },
        Quoted(char),
        Template,
    }
    let mut mask = vec![false; line.len()];
    let mut stack = vec![Mode::Code { depth: 0 }];
    let mut at = 0;
    while at < line.len() {
        let c = line[at];
        let top = stack.len() - 1;
        match stack[top] {
            Mode::Code { depth } => match c {
                '\'' | '"' => stack.push(Mode::Quoted(c)),
                '`' => stack.push(Mode::Template),
                '/' if line.get(at + 1) == Some(&'/') => break,
                '{' => {
                    stack[top] = Mode::Code { depth: depth + 1 };
                    mask[at] = true;
                }
                '}' if depth == 0 && stack.len() > 1 => {
                    stack.pop();
                }
                '}' => {
                    stack[top] = Mode::Code {
                        depth: depth.saturating_sub(1),
                    };
                    mask[at] = true;
                }
                _ => mask[at] = true,
            },
            Mode::Quoted(quote) => {
                if c == '\\' {
                    at += 1;
                } else if c == quote {
                    stack.pop();
                }
            }
            Mode::Template => {
                if c == '\\' {
                    at += 1;
                } else if c == '`' {
                    stack.pop();
                } else if c == '$' && line.get(at + 1) == Some(&'{') {
                    stack.push(Mode::Code { depth: 0 });
                    at += 1;
                }
            }
        }
        at += 1;
    }
    mask
}

fn is_identifier_char(c: char) -> bool {
    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')
}

/// The comparison operator starting at `chars[at]`, longest first, with its
/// length. Arrow `=>`, shifts and assignments are not comparisons.
fn operator_at(chars: &[char], at: usize) -> Option<(Comparison, usize)> {
    let rest = |text: &str| {
        text.chars()
            .enumerate()
            .all(|(offset, expected)| chars.get(at + offset) == Some(&expected))
    };
    let after = |len: usize| chars.get(at + len).copied();
    for (text, comparison) in [
        ("===", Comparison::Equal),
        ("!==", Comparison::NotEqual),
        ("==", Comparison::Equal),
        ("!=", Comparison::NotEqual),
        ("<=", Comparison::LessOrEqual),
        (">=", Comparison::GreaterOrEqual),
    ] {
        if rest(text) {
            return Some((comparison, text.len()));
        }
    }
    let previous = at.checked_sub(1).map(|i| chars[i]);
    match chars.get(at) {
        // `<<`, `<<=`, `=>` never reach here as `<`; `<` followed by `<` is a shift.
        Some('<') if after(1) != Some('<') && previous != Some('<') => Some((Comparison::Less, 1)),
        Some('>')
            if after(1) != Some('>')
                && after(1) != Some('=')
                && !matches!(previous, Some('>' | '=' | '-')) =>
        {
            Some((Comparison::Greater, 1))
        }
        _ => None,
    }
}

/// A plain, optionally negated decimal numeric literal starting at `chars[at]`
/// and the index just after it.
fn number_at(chars: &[char], at: usize) -> Option<(f64, usize)> {
    let mut end = at;
    if chars.get(end) == Some(&'-') {
        end += 1;
        while chars.get(end) == Some(&' ') {
            end += 1;
        }
    }
    let digits_start = end;
    while chars
        .get(end)
        .is_some_and(|c| c.is_ascii_digit() || *c == '.')
    {
        end += 1;
    }
    if end == digits_start || chars.get(end).copied().is_some_and(is_identifier_char) {
        return None;
    }
    let text: String = chars[at..end].iter().filter(|c| **c != ' ').collect();
    Some((text.parse::<f64>().ok()?, end))
}

/// The number or name written just before `chars[end]` (spaces skipped), with
/// the character range it covers.
fn side_before(chars: &[char], mut end: usize) -> Option<(Side, usize, usize)> {
    while end > 0 && chars[end - 1] == ' ' {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_identifier_char(chars[start - 1]) {
        start -= 1;
    }
    let text = |start: usize| chars[start..end].iter().collect::<String>();
    if start == end {
        return None;
    }
    if !chars[start].is_ascii_digit() {
        return Some((Side::Name(text(start)), start, end));
    }
    while start > 0 && (chars[start - 1].is_ascii_digit() || chars[start - 1] == '.') {
        start -= 1;
    }
    // A number that follows a name or a member read (`x1.5`) is not one.
    let (number, number_end) = number_at(chars, start)?;
    (number_end == end
        && !start
            .checked_sub(1)
            .is_some_and(|at| is_identifier_char(chars[at])))
    .then_some((Side::Number(number), start, end))
}

/// The number or name starting at `chars[at]` and the index just after it.
fn side_at(chars: &[char], at: usize) -> Option<(Side, usize)> {
    if let Some((number, end)) = number_at(chars, at) {
        return Some((Side::Number(number), end));
    }
    let end = (at..chars.len())
        .find(|index| !is_identifier_char(chars[*index]))
        .unwrap_or(chars.len());
    (end > at && !chars[at].is_ascii_digit())
        .then(|| (Side::Name(chars[at..end].iter().collect()), end))
}

/// Where on a line a comparison is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    /// The whole condition of a ternary: `n <op> 1 ?` (rule 11).
    TernaryCondition,
    /// A whole operand anywhere a value is written (#17885): a returned
    /// expression, an operand of `&&` or `||`, a call argument, an array
    /// element, a field value, or a ternary condition or arm.
    Operand,
    /// #19444: an [`Position::Operand`] that may also open the line, because
    /// the caller has shown that the line above leaves an operand open.
    ContinuedOperand,
    /// An [`Position::Operand`] that may run to the end of the line, because
    /// the caller checks that the line below ends it (`return ok && a >= 18`
    /// written without a semicolon).
    LineEndOperand,
}

impl Position {
    fn reads_operands(self) -> bool {
        self != Self::TernaryCondition
    }
}

/// Every comparison of two plain numbers or names in `line` that is code and
/// sits in `position`, with the character range it covers, in order.
fn conditions(line: &str, position: Position) -> Vec<(usize, usize, Condition)> {
    let chars: Vec<char> = line.chars().collect();
    let mask = code_mask(&chars);
    let mut found = Vec::new();
    for at in 0..chars.len() {
        let Some((comparison, length)) = operator_at(&chars, at) else {
            continue;
        };
        let Some((left, left_start, _)) = side_before(&chars, at) else {
            continue;
        };
        // What precedes the left side must start a fresh operand, so that
        // the comparison is the whole condition: `(`, `{`, `,`, `:`, `?`, a
        // lone `=`, `return`, or the start of the line.
        let mut before = left_start;
        while before > 0 && chars[before - 1] == ' ' {
            before -= 1;
        }
        let starts_operand = match before.checked_sub(1).map(|i| chars[i]) {
            // A ternary condition may open the line. A bare operand may not:
            // the line can continue `base +` from the line above, where the
            // comparison is not the whole operand.
            None => matches!(
                position,
                Position::TernaryCondition | Position::ContinuedOperand
            ),
            Some('(' | '{' | ',' | ':') => true,
            Some('?') => before >= 2 && !matches!(chars[before - 2], '?' | '.'),
            Some('=') => before < 2 || !matches!(chars[before - 2], '=' | '!' | '<' | '>'),
            Some(c) if is_identifier_char(c) => {
                let mut word_start = before;
                while word_start > 0 && is_identifier_char(chars[word_start - 1]) {
                    word_start -= 1;
                }
                chars[word_start..before].iter().collect::<String>() == "return"
            }
            // `x && param >= 1`, `x || param >= 1`, `[param >= 1]`: the
            // comparison binds tighter than the operator before it.
            Some('&') => position.reads_operands() && before >= 2 && chars[before - 2] == '&',
            Some('|') => position.reads_operands() && before >= 2 && chars[before - 2] == '|',
            Some('[') => position.reads_operands(),
            // `(v, t) => v <= t || "no"`: an arrow's expression body.
            Some('>') => position.reads_operands() && before >= 2 && chars[before - 2] == '=',
            Some(_) => false,
        };
        if !starts_operand {
            continue;
        }
        let mut right_start = at + length;
        while chars.get(right_start) == Some(&' ') {
            right_start += 1;
        }
        let Some((right, right_end)) = side_at(&chars, right_start) else {
            continue;
        };
        // The comparison ends the condition: `?`, not `??` or `?.`.
        let mut after = right_end;
        while chars.get(after) == Some(&' ') {
            after += 1;
        }
        let ends_condition =
            chars.get(after) == Some(&'?') && !matches!(chars.get(after + 1), Some('?' | '.'));
        // As an operand the comparison must also end there: nothing that
        // binds tighter than it (`+`, `*`, a member read) may follow the
        // right side.
        // The end of the line does not end it: the next line may continue
        // the right side with `+ 2`, which would move the boundary. The
        // continued (#19444) and line-end readings are the exception,
        // because their caller checks the line below.
        let ends_operand = match chars.get(after) {
            Some(')' | '}' | ']' | ',' | ';' | ':') => true,
            Some('&') => chars.get(after + 1) == Some(&'&'),
            Some('|') => chars.get(after + 1) == Some(&'|'),
            None => matches!(
                position,
                Position::ContinuedOperand | Position::LineEndOperand
            ),
            Some(_) => false,
        };
        if !(ends_condition || position.reads_operands() && ends_operand) {
            continue;
        }
        if !mask[left_start..right_end].iter().all(|code| *code) {
            continue;
        }
        let condition = Condition {
            left,
            comparison,
            right,
        };
        if condition.subject().is_some() {
            found.push((left_start, right_end, condition));
        }
    }
    found
}

/// `Some` when the two lines differ only in the operator or literal of one
/// ternary-condition comparison on the same identifier.
pub(crate) fn ts_comparison_edit(old_line: &str, new_line: &str) -> Option<ComparisonEdit> {
    comparison_edit_in(old_line, new_line, Position::TernaryCondition)
}

/// #17885: `Some` when the two lines differ only in the operator or literal
/// of one comparison written as a whole operand: `return ok && a >= 1`, `Boolean(a >= 1)`, `[a >= 1]`, `ok: a >= 18,`. Whatever the
/// comparison feeds, a call whose argument both comparisons treat alike gives
/// the same result before and after the edit.
pub(crate) fn ts_operand_comparison_edit(old_line: &str, new_line: &str) -> Option<ComparisonEdit> {
    comparison_edit_in(old_line, new_line, Position::Operand)
}

fn comparison_edit_in(
    old_line: &str,
    new_line: &str,
    position: Position,
) -> Option<ComparisonEdit> {
    let (old_line, new_line) = (old_line.trim(), new_line.trim());
    let old = conditions(old_line, position);
    let new = conditions(new_line, position);
    if old.len() != new.len() || old.is_empty() {
        return None;
    }
    let normalize = |line: &str, found: &[(usize, usize, Condition)]| {
        let mut chars: Vec<char> = line.chars().collect();
        for (start, end, _) in found.iter().rev() {
            drop(chars.splice(*start..*end, ['@']));
        }
        chars.into_iter().collect::<String>()
    };
    if normalize(old_line, &old) != normalize(new_line, &new) {
        return None;
    }
    let mut differing = old.iter().zip(&new).filter(|((_, _, a), (_, _, b))| a != b);
    let ((old_start, old_end, before), (new_start, new_end, after)) = differing.next()?;
    let subject = before.subject()?;
    if differing.next().is_some()
        || after.subject() != Some(subject)
        || before.restates(after, &|_| None)
    {
        return None;
    }
    let text = |line: &str, start: usize, end: usize| {
        line.chars()
            .skip(start)
            .take(end - start)
            .collect::<String>()
    };
    Some(ComparisonEdit {
        parameter: subject.to_string(),
        old_text: text(old_line, *old_start, *old_end),
        new_text: text(new_line, *new_start, *new_end),
        old: before.clone(),
        new: after.clone(),
        operand: position.reads_operands(),
    })
}

/// The code of `line` with a trailing `//` comment and outer spaces removed.
fn code_text(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut at = 0;
    let mut quote = None;
    while at < chars.len() {
        match (quote, chars[at]) {
            (Some(_), '\\') => at += 1,
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"' | '`') => quote = Some(chars[at]),
            (None, '/') if chars.get(at + 1) == Some(&'/') => break,
            _ => {}
        }
        at += 1;
    }
    chars[..at].iter().collect::<String>().trim().to_string()
}

/// Whether the line above ends by opening a fresh operand: a trailing `&&`,
/// `||`, `=>`, lone `?`, `(`, `[` or `,`. A trailing `+`, `=` or `return` does
/// not: the next line then is not a whole operand, or never runs.
fn leaves_operand_open(line_above: &str) -> bool {
    let code = code_text(line_above);
    if ["&&", "||", "=>"].iter().any(|end| code.ends_with(end)) {
        return true;
    }
    match code.strip_suffix('?') {
        Some(rest) => !rest.ends_with('?'),
        None => code.ends_with(['(', '[', ',']),
    }
}

/// Whether the line below lets a comparison that ends the changed line end
/// its operand there: it opens with a closer, a separator, `&&`, `||` or a
/// lone `?`, none of which binds tighter than the comparison.
fn closes_operand(line_below: &str) -> bool {
    let code = code_text(line_below);
    if code.starts_with("&&") || code.starts_with("||") {
        return true;
    }
    match code.strip_prefix('?') {
        Some(rest) => !rest.starts_with(['?', '.']),
        None => code.starts_with([')', ']', '}', ',', ';', ':']),
    }
}

/// [`ts_operand_comparison_edit`] for a comparison that needs the lines around
/// it to show it is a whole operand. #19444: one that opens a continuation
/// line (`return ready &&` above, `a > 60;` changed) needs a line above that
/// leaves an operand open. One that runs to the end of the changed line
/// (`return ok && a > 18` without a semicolon) needs a line below that closes
/// it. `None` otherwise, which keeps the ladder verdict.
pub(crate) fn ts_continued_operand_comparison_edit(
    line_above: &str,
    old_line: &str,
    new_line: &str,
    line_below: Option<&str>,
) -> Option<ComparisonEdit> {
    let position = if leaves_operand_open(line_above) {
        Position::ContinuedOperand
    } else {
        Position::LineEndOperand
    };
    let edit = comparison_edit_in(old_line, new_line, position)?;
    let runs_to_line_end = new_line.trim_end().ends_with(&edit.new_text);
    (!runs_to_line_end || line_below.is_some_and(closes_operand)).then_some(edit)
}

/// [`ts_continued_operand_comparison_edit`] for the changed `line` of
/// `owner`, reading the lines around it from the owner's source. `None` when
/// the source does not hold the new line there, or a template literal is open
/// across the line break.
pub(crate) fn ts_continued_operand_comparison_edit_at(
    line: usize,
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<ComparisonEdit> {
    let lines = owner_source_lines(owner, workspace_root)?;
    let at = line.checked_sub(owner.start_line)?;
    let above = match at.checked_sub(1) {
        Some(at) => lines.get(at)?.as_str(),
        None => "",
    };
    // An arrow owner's source stops before the `;` that ends its statement.
    let statement = |line: &str| line.trim().trim_end_matches(';').to_string();
    // Its first line starts at the arrow, after `export const f = `.
    let (held, changed) = (statement(lines.get(at)?), statement(new_line));
    let before_owner = changed.strip_suffix(&held)?;
    if held.is_empty() || !(before_owner.is_empty() || at == 0) {
        return None;
    }
    let backticks = |text: &String| text.matches('`').count();
    if lines[..at].iter().map(backticks).sum::<usize>() % 2 != 0 {
        return None;
    }
    ts_continued_operand_comparison_edit(
        above,
        old_line,
        new_line,
        // The owner ends with its last line, and so does an operand there.
        Some(lines.get(at + 1).map_or(";", String::as_str)),
    )
    .filter(|edit| !before_owner.contains(&edit.new_text))
}

impl ComparisonEdit {
    /// A whole returned relational comparison on each side. Restrict both
    /// bounds to exact decimal integers before relying on the numeric model.
    ///
    /// #19511: a return written without a semicolon ends at the line break,
    /// so the comparison is read as [`Position::ContinuedOperand`], which
    /// admits the end of the line. That alone cannot rule out a next line
    /// that continues the expression (`|| qty < 0`); the only caller,
    /// `direct_comparison::witness`, pins the parsed return statement to this
    /// one line before it relies on the edit.
    pub(super) fn returned(old: &str, new: &str) -> Option<Self> {
        let edit = comparison_edit_in(old, new, Position::ContinuedOperand)?;
        for (line, text, operator) in [
            (old, &edit.old_text, edit.old.comparison),
            (new, &edit.new_text, edit.new.comparison),
        ] {
            let expression = line.trim().strip_prefix("return ")?.trim();
            if expression.strip_suffix(';').unwrap_or(expression).trim() != text
                || matches!(operator, Comparison::Equal | Comparison::NotEqual)
            {
                return None;
            }
            let bound = text
                .strip_prefix(&edit.parameter)?
                .trim_start()
                .strip_prefix(['<', '>'])?;
            let bound = bound.strip_prefix('=').unwrap_or(bound).trim();
            let value = boundary_input::integer_literal(bound)?;
            if !boundary_input::is_safe_number_integer(value) {
                return None;
            }
        }
        Some(edit)
    }

    /// The old and new results when the compared name holds `value`. `None`
    /// when either comparison reads a second name.
    pub(super) fn results(&self, value: f64) -> Option<(bool, bool)> {
        self.results_with(&|name| (name == self.parameter).then_some(value))
    }

    /// The old and new results when `value_of` gives each name its number.
    fn results_with(&self, value_of: &impl Fn(&str) -> Option<f64>) -> Option<(bool, bool)> {
        Some((self.old.holds(value_of)?, self.new.holds(value_of)?))
    }

    /// The names either comparison reads.
    fn names(&self) -> impl Iterator<Item = &str> {
        [
            &self.old.left,
            &self.old.right,
            &self.new.left,
            &self.new.right,
        ]
        .into_iter()
        .filter_map(Side::name)
    }

    /// How the two sides must relate for the two comparisons to disagree,
    /// when only the operator changes between the same two names.
    fn differing_relation(&self) -> Option<&'static str> {
        let (Side::Name(_), Side::Name(_)) = (&self.new.left, &self.new.right) else {
            return None;
        };
        if (&self.old.left, &self.old.right) != (&self.new.left, &self.new.right) {
            return None;
        }
        [(0.0, "equals"), (-1.0, "is below"), (1.0, "is above")]
            .into_iter()
            .find(|(left, _)| {
                self.old.comparison.holds(*left, 0.0) != self.new.comparison.holds(*left, 0.0)
            })
            .map(|(_, relation)| relation)
    }

    /// The input the edit needs, for the message.
    fn differing_case(&self) -> String {
        if let (Some(relation), Some(left), Some(right)) = (
            self.differing_relation(),
            self.new.left.name(),
            self.new.right.name(),
        ) {
            return format!("Add a case where `{left}` {relation} `{right}`.");
        }
        match self.differing_value() {
            Some(value) => format!("Add a case where `{}` is `{value}`.", self.parameter),
            None => format!("Add a case where `{}` separates the two.", self.parameter),
        }
    }

    /// A whole number where the two comparisons disagree, for the message.
    pub(crate) fn differing_value(&self) -> Option<i64> {
        let center = [&self.new.left, &self.new.right]
            .into_iter()
            .find_map(|side| match side {
                Side::Number(number) => Some(number.round()),
                Side::Name(_) => None,
            })?;
        // A literal beyond i64 cannot be named as a whole-number input.
        if !center.is_finite() || center < i64::MIN as f64 || center >= i64::MAX as f64 {
            return None;
        }
        let base = center as i64;
        (0..=3i64)
            .flat_map(|step| [step, -step])
            .filter_map(|step| base.checked_add(step))
            .find(|candidate| {
                self.results(*candidate as f64)
                    .is_some_and(|(old, new)| old != new)
            })
    }

    /// The rule 11 limitation: what the change did and the input that would
    /// tell the two comparisons apart.
    pub(crate) fn limitation(&self, owner_name: &str) -> String {
        let add = self.differing_case();
        let other = self.names().find(|name| *name != self.parameter);
        let inputs = match other {
            Some(other) => format!("values of `{}` and `{other}`", self.parameter),
            None => format!("a `{}`", self.parameter),
        };
        let noun = if self.operand {
            "comparison"
        } else {
            "condition"
        };
        format!(
            "The change to `{owner_name}` only turns the {noun} `{}` into `{}`, and every tested call passes {inputs} the two comparisons treat alike, so the edit is not discriminated. {add}",
            self.old_text, self.new_text
        )
    }
}

/// Check every observed owner call. Any piece that cannot be read, from an
/// unmapped relation to a non-literal argument or a call that leaves the
/// compared parameter unbound, reads `Discriminates`, which keeps the ladder
/// verdict. `only_change` says the edit is its file's only change, so a
/// module constant the comparison reads had the same value before it.
pub(crate) fn ts_comparison_witness(
    edit: &ComparisonEdit,
    only_change: bool,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> ComparisonWitness {
    witness_or_keep(
        edit,
        only_change,
        owner,
        candidates,
        all_tests,
        alias_map,
        workspace_root,
    )
    .unwrap_or(ComparisonWitness::Discriminates)
}

/// RIPR-SPEC-0246 rule 11 wording inside the #9497 unexercised returned-
/// expression limitation: the ladder already demotes a same-outcome returned
/// expression, and when the edit is a ternary comparison every observed owner
/// call proves with a plain numeric literal, the ladder names the condition
/// and a differing value instead of the generic changed-arm note. `None`
/// keeps the generic note: any piece the rule 11 reader cannot read (a
/// variable or expression argument, a rebound parameter, a call it cannot
/// see) fails open to the generic limitation.
pub(crate) fn ts_unexercised_comparison_limitation(
    old_line_text: &str,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let edit = ts_comparison_edit(old_line_text, line_text)?;
    if ts_comparison_witness(
        &edit,
        false,
        owner,
        candidates,
        all_tests,
        alias_map,
        workspace_root,
    ) != ComparisonWitness::SameOutcome
    {
        return None;
    }
    Some(edit.limitation(&owner.name))
}

fn witness_or_keep(
    edit: &ComparisonEdit,
    only_change: bool,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<ComparisonWitness> {
    // A name that is no parameter must be a numeric `const` of the owner's
    // own module, which no declaration inside the owner hides.
    let source = owner.source_text.as_deref()?;
    let mut constants: Vec<(&str, f64)> = Vec::new();
    for name in edit.names() {
        if !owner.params.iter().any(|param| param == name) {
            if !only_change || !ts_parameter_is_stable(source, name) {
                return None;
            }
            let value = ts_owner_module_constant_value(name, owner, workspace_root)?;
            constants.push((name, value.parse().ok()?));
        }
    }
    if edit
        .names()
        .all(|name| constants.iter().any(|(constant, _)| *constant == name))
    {
        return None;
    }
    let constant_value = |name: &str| {
        let constant = constants.iter().find(|(constant, _)| *constant == name);
        constant.map(|(_, value)| *value)
    };
    // `age >= 18` naming its bound `age >= LIMIT` asks for no new input.
    if edit.old.restates(&edit.new, &constant_value) {
        return None;
    }
    for bindings in observed_numeric_calls(owner, candidates, all_tests, alias_map, workspace_root)?
    {
        let value_of = |name: &str| {
            let argument = bindings.iter().find(|(param, _)| param == name);
            argument
                .map(|(_, value)| *value)
                .or_else(|| constant_value(name))
        };
        let (old, new) = edit.results_with(&value_of)?;
        if old != new {
            return Some(ComparisonWitness::Discriminates);
        }
    }
    Some(ComparisonWitness::SameOutcome)
}
