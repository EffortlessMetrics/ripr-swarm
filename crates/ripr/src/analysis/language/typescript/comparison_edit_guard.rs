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
}

/// `param <op> literal` as written in a ternary condition.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Condition<'a> {
    parameter: &'a str,
    comparison: Comparison,
    literal: f64,
}

/// One changed ternary-condition comparison on a changed line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComparisonEdit {
    /// The owner parameter both comparisons read.
    pub(crate) parameter: String,
    /// The old and new comparison as written (`n === 1`, `n <= 1`).
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    old: (Comparison, f64),
    new: (Comparison, f64),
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
    c.is_alphanumeric() || matches!(c, '_' | '$')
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

/// Where on a line a `param <op> number` comparison is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    /// The whole condition of a ternary: `param <op> number ?` (rule 11).
    TernaryCondition,
    /// A whole operand anywhere a value is written (#17885): a returned
    /// expression, an operand of `&&` or `||`, a call argument, an array
    /// element, a field value, or a ternary condition or arm.
    Operand,
    /// #19444: an [`Position::Operand`] that may also open the line, because
    /// the caller has shown that the line above leaves an operand open.
    ContinuedOperand,
}

impl Position {
    fn reads_operands(self) -> bool {
        matches!(self, Self::Operand | Self::ContinuedOperand)
    }
}

/// Every `param <op> number` comparison of `line` that is code and sits in
/// `position`, with the character range it covers, in order.
fn conditions(line: &str, position: Position) -> Vec<(usize, usize, Condition<'_>)> {
    let chars: Vec<char> = line.chars().collect();
    let mask = code_mask(&chars);
    let byte_of: Vec<usize> = line
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(line.len()))
        .collect();
    let mut found = Vec::new();
    for at in 0..chars.len() {
        let Some((comparison, length)) = operator_at(&chars, at) else {
            continue;
        };
        // `param` immediately before the operator.
        let mut ident_end = at;
        while ident_end > 0 && chars[ident_end - 1] == ' ' {
            ident_end -= 1;
        }
        let mut ident_start = ident_end;
        while ident_start > 0 && is_identifier_char(chars[ident_start - 1]) {
            ident_start -= 1;
        }
        if ident_start == ident_end || chars[ident_start].is_ascii_digit() {
            continue;
        }
        // What precedes the identifier must start a fresh operand, so that
        // the comparison is the whole condition: `(`, `{`, `,`, `:`, `?`, a
        // lone `=`, `return`, or the start of the line.
        let mut before = ident_start;
        while before > 0 && chars[before - 1] == ' ' {
            before -= 1;
        }
        let starts_operand = match before.checked_sub(1).map(|i| chars[i]) {
            // A ternary condition may open the line. A bare operand may not:
            // the line can continue `base +` from the line above, where the
            // comparison is not the whole operand.
            None => position != Position::Operand,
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
            Some(_) => false,
        };
        if !starts_operand {
            continue;
        }
        let mut number_start = at + length;
        while chars.get(number_start) == Some(&' ') {
            number_start += 1;
        }
        let Some((literal, number_end)) = number_at(&chars, number_start) else {
            continue;
        };
        // The comparison ends the condition: `?`, not `??` or `?.`.
        let mut after = number_end;
        while chars.get(after) == Some(&' ') {
            after += 1;
        }
        let ends_condition =
            chars.get(after) == Some(&'?') && !matches!(chars.get(after + 1), Some('?' | '.'));
        // As an operand the comparison must also end there: nothing that
        // binds tighter than it (`+`, `*`, a member read) may follow the
        // number.
        // The end of the line does not end it: the next line may continue
        // the number with `+ 2`, which would move the boundary. The
        // continued reading (#19444) is the exception, because its caller
        // checks the line below.
        let ends_operand = match chars.get(after) {
            Some(')' | '}' | ']' | ',' | ';' | ':') => true,
            Some('&') => chars.get(after + 1) == Some(&'&'),
            Some('|') => chars.get(after + 1) == Some(&'|'),
            None => position == Position::ContinuedOperand,
            Some(_) => false,
        };
        if !(ends_condition || position.reads_operands() && ends_operand) {
            continue;
        }
        if !mask[ident_start..number_end].iter().all(|code| *code) {
            continue;
        }
        found.push((
            ident_start,
            number_end,
            Condition {
                parameter: &line[byte_of[ident_start]..byte_of[ident_end]],
                comparison,
                literal,
            },
        ));
    }
    found
}

/// `Some` when the two lines differ only in the operator or literal of one
/// ternary-condition comparison on the same identifier.
pub(crate) fn ts_comparison_edit(old_line: &str, new_line: &str) -> Option<ComparisonEdit> {
    comparison_edit_in(old_line, new_line, Position::TernaryCondition)
}

/// #17885: `Some` when the two lines differ only in the operator or literal
/// of one `param <op> number` comparison written as a whole operand: `return
/// ok && a >= 1`, `Boolean(a >= 1)`, `[a >= 1]`, `ok: a >= 18,`. Whatever the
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
    let normalize = |line: &str, found: &[(usize, usize, Condition<'_>)]| {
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
    if differing.next().is_some() || before.parameter != after.parameter {
        return None;
    }
    let text = |line: &str, start: usize, end: usize| {
        line.chars()
            .skip(start)
            .take(end - start)
            .collect::<String>()
    };
    Some(ComparisonEdit {
        parameter: before.parameter.to_string(),
        old_text: text(old_line, *old_start, *old_end),
        new_text: text(new_line, *new_start, *new_end),
        old: (before.comparison, before.literal),
        new: (after.comparison, after.literal),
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
/// `||`, lone `?`, `(`, `[` or `,`. A trailing `+`, `=` or `return` does not:
/// the next line then is not a whole operand, or never runs.
fn leaves_operand_open(line_above: &str) -> bool {
    let code = code_text(line_above);
    if code.ends_with("&&") || code.ends_with("||") {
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

/// #19444: [`ts_operand_comparison_edit`] for a comparison that opens a
/// continuation line (`return ready &&` above, `a > 60;` changed). The line
/// above must leave an operand open, and when the comparison runs to the end
/// of the changed line the line below must close it; `None` otherwise, which
/// keeps the ladder verdict.
pub(crate) fn ts_continued_operand_comparison_edit(
    line_above: &str,
    old_line: &str,
    new_line: &str,
    line_below: Option<&str>,
) -> Option<ComparisonEdit> {
    if !leaves_operand_open(line_above) {
        return None;
    }
    let edit = comparison_edit_in(old_line, new_line, Position::ContinuedOperand)?;
    let code = code_text(new_line);
    if code.ends_with(|c: char| c.is_ascii_digit() || c == '.')
        && !line_below.is_some_and(closes_operand)
    {
        return None;
    }
    Some(edit)
}

/// [`ts_continued_operand_comparison_edit`] for the changed `line` of
/// `owner`, reading the lines around it from the owner's source. `None` when
/// the changed line opens or closes the owner, the source does not hold the
/// new line there, or a template literal is open across the line break.
pub(crate) fn ts_continued_operand_comparison_edit_at(
    line: usize,
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<ComparisonEdit> {
    let lines = owner_source_lines(owner, workspace_root)?;
    let at = line.checked_sub(owner.start_line)?;
    let (above, here) = (lines.get(at.checked_sub(1)?)?, lines.get(at)?);
    if here.trim() != new_line.trim() {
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
        lines.get(at + 1).map(String::as_str),
    )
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
        for (line, text, (operator, _)) in [
            (old, &edit.old_text, edit.old),
            (new, &edit.new_text, edit.new),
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
            let value = boundary_input::integer_literal(bound.strip_prefix('-').unwrap_or(bound))?;
            if !boundary_input::is_safe_number_integer(value) {
                return None;
            }
        }
        Some(edit)
    }

    pub(super) fn results(&self, value: f64) -> (bool, bool) {
        (
            self.old.0.holds(value, self.old.1),
            self.new.0.holds(value, self.new.1),
        )
    }

    /// Whether the two comparisons give different answers for `value`.
    fn differs_at(&self, value: f64) -> bool {
        let (old, new) = self.results(value);
        old != new
    }

    /// A whole number where the two comparisons disagree, for the message.
    pub(crate) fn differing_value(&self) -> Option<i64> {
        let center = self.new.1.round();
        // A literal beyond i64 cannot be named as a whole-number input.
        if !center.is_finite() || center < i64::MIN as f64 || center >= i64::MAX as f64 {
            return None;
        }
        let base = center as i64;
        (0..=3i64)
            .flat_map(|step| [step, -step])
            .filter_map(|step| base.checked_add(step))
            .find(|candidate| self.differs_at(*candidate as f64))
    }

    /// The rule 11 limitation: what the change did and the input that would
    /// tell the two comparisons apart.
    pub(crate) fn limitation(&self, owner_name: &str) -> String {
        let add = match self.differing_value() {
            Some(value) => format!("Add a case where `{}` is `{value}`.", self.parameter),
            None => format!("Add a case where `{}` separates the two.", self.parameter),
        };
        let noun = if self.operand {
            "comparison"
        } else {
            "condition"
        };
        format!(
            "The change to `{owner_name}` only turns the {noun} `{}` into `{}`, and every tested call passes a `{}` the two comparisons treat alike, so the edit is not discriminated. {add}",
            self.old_text, self.new_text, self.parameter
        )
    }
}

/// Check every observed owner call. Any piece that cannot be read, from an
/// unmapped relation to a non-literal argument or a call that leaves the
/// compared parameter unbound, reads `Discriminates`, which keeps the ladder
/// verdict.
pub(crate) fn ts_comparison_witness(
    edit: &ComparisonEdit,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> ComparisonWitness {
    witness_or_keep(
        edit,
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
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<ComparisonWitness> {
    if !owner.params.contains(&edit.parameter) {
        return None;
    }
    for bindings in observed_numeric_calls(owner, candidates, all_tests, alias_map, workspace_root)?
    {
        let (_, value) = bindings.iter().find(|(name, _)| *name == edit.parameter)?;
        if !value.is_finite() || edit.differs_at(*value) {
            return Some(ComparisonWitness::Discriminates);
        }
    }
    Some(ComparisonWitness::SameOutcome)
}
