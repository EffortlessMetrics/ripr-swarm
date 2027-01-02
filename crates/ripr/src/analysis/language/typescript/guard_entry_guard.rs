//! A changed line inside an `if` arm that no related test call enters (#8569).
//!
//! `if (coupon === "HALF") { total = total / 3; }` runs its body only when
//! the call's `coupon` is `"HALF"`. When every related test calls the owner
//! with literal inputs that provably leave the guard untaken, the changed
//! line never executes under the suite, so a strong oracle elsewhere in the
//! test passes on both versions: reach plus a strong oracle does not
//! discriminate the change. This is the TypeScript counterpart of the Rust
//! guard-entry rule (RIPR-SPEC-0263) and the Python guarded-arm gate.
//!
//! The rule only withdraws credit, and only on proof. A condition it cannot
//! read (member access, calls other than the string tests of
//! `CallInputs::string_test`, a rebound or defaulted parameter, a computed
//! or non-literal argument) is `None`, which never excludes a call, so the
//! existing verdict stands. This module reads structure and evaluates
//! literals; which calls a test makes is the classifier's glue.

use super::parse::parse_on_worker;
use super::{source_type_for, ts_mask_literals_and_comments, ts_parameter_is_stable};
use oxc_ast::ast::{ArrayExpressionElement, Expression};
use oxc_parser::Parser;
use std::path::Path;

pub(crate) mod jsx_prop_arm;
mod other_exits;

/// One condition an enclosing block needs (`want == true`) or needs to be
/// false (`want == false`, an `else` arm) for the changed line to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GuardCondition {
    pub(crate) text: String,
    pub(crate) want: bool,
    /// Statements before a braced top-level if, indexed in the owner source.
    entry_prefix: Option<std::ops::Range<usize>>,
    /// The condition guards an early `return` / `throw` before the changed
    /// line, not a block around it.
    pub(crate) early_exit: bool,
    /// How a reader sees the block when `text` is a derived test: the
    /// `for (const x of xs)` head behind `xs.length > 0`.
    shown: Option<String>,
    /// See [`GuardCondition::counting_new_sets`]; off for every other reader.
    counts_new_sets: bool,
}

impl GuardCondition {
    /// A single unbraced statement entered when this condition holds.
    pub(super) fn inline(text: String) -> Self {
        Self {
            text,
            want: true,
            ..Self::default()
        }
    }

    /// The guard that opens a function body: `entry_at` is where the body
    /// starts in the owner source, so no statement runs before it.
    pub(super) fn entry(text: String, want: bool, entry_at: usize) -> Self {
        Self {
            text,
            want,
            entry_prefix: Some(entry_at..entry_at),
            ..Self::default()
        }
    }

    /// `text` must hold (`want`), or must not, for a line to run.
    pub(super) fn needed(text: String, want: bool) -> Self {
        Self {
            text,
            want,
            ..Self::default()
        }
    }

    /// Lets this condition read `param.size` from a `new Set(..)` argument.
    /// Only for a caller that checked the test file does not bind `Set`.
    pub(super) fn counting_new_sets(mut self) -> Self {
        self.counts_new_sets = true;
        self
    }

    /// The condition as a reader would write the arm's guard.
    pub(crate) fn display(&self) -> String {
        let text = self.shown.as_ref().unwrap_or(&self.text);
        if self.want {
            text.clone()
        } else {
            format!("!({text})")
        }
    }

    /// Replace the text with one that names only parameters and literals.
    /// It no longer reads what the statements before the guard bind.
    pub(crate) fn write_out(&mut self, text: String) {
        self.text = text;
        self.entry_prefix = None;
    }
}

/// A literal value a test passes or a guard compares against.
#[derive(Clone, Debug, PartialEq)]
enum Lit {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Undef,
}

impl Lit {
    fn truthy(&self) -> bool {
        match self {
            Lit::Num(n) => *n != 0.0,
            Lit::Str(s) => !s.is_empty(),
            Lit::Bool(b) => *b,
            Lit::Null | Lit::Undef => false,
        }
    }

    fn nullish(&self) -> bool {
        matches!(self, Lit::Null | Lit::Undef)
    }

    fn same_kind(&self, other: &Lit) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// The final throw of a function that first returns its nonzero argument.
/// The throw runs only when the early return is *not* taken. Its caller
/// checks that the isolated diff changed just the thrown Error message.
pub(crate) fn isolated_throw_after_return(
    source: &str,
    start_line: usize,
    line: usize,
    changed: &str,
    name: &str,
    params: &[String],
) -> Option<GuardCondition> {
    let [param] = params else { return None };
    // The evaluator reads `undefined` as a literal before looking up bindings.
    if param == "undefined" || line.checked_sub(start_line) != Some(2) {
        return None;
    }
    let mut lines = source.lines().map(str::trim);
    let header = lines.next()?;
    let header = header.strip_prefix("export ").unwrap_or(header);
    let signature = format!("function {name}({param}: number)");
    let tail = header.strip_prefix(&signature)?.trim();
    if !matches!(tail, "{" | ": number {") {
        return None;
    }
    let guard = lines.next()?.strip_prefix("if")?.trim_start();
    let (condition, statement) = guard.strip_prefix('(')?.split_once(')')?;
    let (left, right) = condition.split_once("!==")?;
    if left.trim() != param
        || right.trim() != "0"
        || statement.trim() != format!("return {param};")
        || lines.next()? != changed.trim()
        || !changed.trim_start().starts_with("throw new Error(")
        || lines.next()? != "}"
        || lines.next().is_some()
    {
        return None;
    }
    Some(GuardCondition {
        text: condition.trim().to_owned(),
        want: false,
        entry_prefix: None,
        early_exit: false,
        shown: None,
        counts_new_sets: false,
    })
}

/// An inline guard shares its line with the throw. Only the message may
/// change, so the same condition must exclude the throw on both sides.
/// The caller has checked the message diff and the unique throw site.
pub(crate) fn inline_throw_guard(
    source: &str,
    start_line: usize,
    line: usize,
    changed: &str,
    name: &str,
    params: &[String],
) -> Option<GuardCondition> {
    if line.checked_sub(start_line) != Some(1) || source.contains('\r') {
        return None;
    }
    let mut lines = source.lines().map(str::trim);
    let header = lines.next()?;
    let header = header.strip_prefix("export ").unwrap_or(header);
    let (bindings, tail) = header
        .strip_prefix(&format!("function {name}("))?
        .split_once(')')?;
    if !matches!(tail.trim(), "{" | ": number {")
        || bindings.split(',').count() != params.len()
        || lines.next()? != changed.trim()
    {
        return None;
    }
    for (binding, param) in bindings.split(',').zip(params) {
        let binding = binding.trim();
        if binding != param
            && !binding
                .split_once(':')
                .is_some_and(|(p, t)| p.trim() == param && t.trim() == "number")
        {
            return None;
        }
    }
    let (condition, statement) = changed
        .trim()
        .strip_prefix("if")?
        .trim_start()
        .strip_prefix('(')?
        .split_once(')')?;
    let (param, zero) = condition.split_once("===")?;
    let message = statement
        .trim()
        .trim_end_matches(';')
        .strip_prefix("throw new Error(")?
        .strip_suffix(')')?;
    if zero.trim() != "0"
        || param.trim() == "undefined"
        || !params.iter().any(|p| p == param.trim())
        || !matches!(parse_literal(message), Some(Lit::Str(_)))
    {
        return None;
    }
    Some(GuardCondition {
        text: condition.trim().to_owned(),
        want: true,
        ..GuardCondition::default()
    })
}

/// Whether this call is shown to meet every condition. An unread one is not met.
pub(crate) fn call_meets_all(inputs: &CallInputs<'_>, conditions: &[GuardCondition]) -> bool {
    conditions
        .iter()
        .all(|condition| inputs.evaluate(condition) == Some(condition.want))
}

/// The `if` / `else if` / `else` conditions enclosing the changed line, from
/// the owner's own source, or `None` when the line is not exactly located or
/// sits under no readable conditional arm. A first-level `if` before the line
/// whose arm always returns or throws (#17978) is one more condition, needed
/// false: a call that takes that early exit never runs the line.
pub(crate) fn enclosing_conditions(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
) -> Option<Vec<GuardCondition>> {
    let wanted = line_text.trim();
    // A line that opens with `}` closes a block the scan would count as
    // still open, and CRLF text shifts the byte offsets the scan relies on.
    if wanted.is_empty() || wanted.starts_with('}') || owner_source.contains('\r') {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    // Located by position only: a deleted line's text is gone from the new
    // side, and another identical line elsewhere is not the changed one.
    let index = changed_line
        .checked_sub(start_line)
        .filter(|at| lines.get(*at).is_some_and(|line| line.trim() == wanted))?;
    let line_start: usize = lines[..index]
        .iter()
        .map(|line| line.chars().count() + 1)
        .sum();

    if body_declares_methods(owner_source) {
        return None;
    }
    let masked = ts_mask_literals_and_comments(owner_source);
    let mut original: Vec<char> = owner_source.chars().collect();
    let masked_chars: Vec<char> = masked.chars().collect();
    if original.len() != masked_chars.len() {
        return None;
    }
    // The scan counts characters. The condition readers below also slice the
    // original text at offsets of the mask, which writes one space for each
    // character of a comment or literal, so those characters must be one byte
    // wide: a comment's text is dropped, a non-ASCII literal is refused.
    if !owner_source.is_ascii()
        && let Some(code) = super::committed_snapshot::blank_comments(owner_source)
    {
        for (slot, kept) in original.iter_mut().zip(code.chars()) {
            if kept == ' ' && !slot.is_ascii() {
                *slot = ' ';
            }
        }
    }
    if original
        .iter()
        .zip(&masked_chars)
        .any(|(ch, kept)| ch.len_utf8() != kept.len_utf8())
    {
        return None;
    }
    let target = line_start.min(original.len());
    // An entry prefix is read back from the source text, by byte.
    let byte_offsets: Vec<usize> = owner_source.char_indices().map(|(at, _)| at).collect();
    let byte_offset = |at: usize| byte_offsets.get(at).copied().unwrap_or(owner_source.len());

    let mut stack: Vec<Block> = Vec::new();
    // Conditions a following `else` arm inherits from the block just closed.
    let mut chain: Option<Vec<GuardCondition>> = None;
    let mut closing_conditions: Vec<Vec<GuardCondition>> = Vec::new();
    let mut segment_start = 0usize;
    let mut body_start = None;
    let mut parens = 0usize;
    let mut prior_exits = PriorExits::default();
    for (at, c) in masked_chars.iter().enumerate().take(target) {
        match c {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            ';' if parens == 0 => {
                prior_exits.statement(&mut stack, &masked_chars, &original, segment_start..at);
                prior_exits.other_statement(
                    &stack,
                    &masked_chars[segment_start..at],
                    chain.as_deref(),
                );
                let depth = stack.len();
                if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
                    let segment: String = masked_chars[segment_start..at].iter().collect();
                    let segment_original: String = original[segment_start..at].iter().collect();
                    let rest = absorb_clause(block, &segment, &segment_original);
                    let rest = segment[rest..].trim_start();
                    block.terminal = !has_label_word(rest) && ends_clause(rest);
                    if depth == 2 && block.terminal && starts_exit(rest) {
                        PriorExits::clause(block, &masked_chars[..at], &original[..at]);
                    }
                }
                chain = None;
                segment_start = at + 1;
            }
            '{' if parens == 0 => {
                // #21149: code written without semicolons ends a statement
                // at its line break, so the head is the last statement of
                // the segment, and what precedes it is earlier statements.
                if stack.last().is_none_or(|block| block.switch.is_none()) {
                    let head = last_statement_start(&masked_chars, segment_start..at);
                    if head != segment_start {
                        for piece in line_statements(&masked_chars[segment_start..head]) {
                            prior_exits.statement(
                                &mut stack,
                                &masked_chars,
                                &original,
                                segment_start + piece.start..segment_start + piece.end,
                            );
                        }
                        chain = None;
                        segment_start = head;
                    }
                }
                let mut header: String = masked_chars[segment_start..at].iter().collect();
                let mut header_original: String = original[segment_start..at].iter().collect();
                if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
                    let rest = absorb_clause(block, &header, &header_original);
                    header = header[rest..].to_string();
                    header_original = header_original[rest..].to_string();
                }
                let switch = switch_discriminant(&header, &header_original);
                let (conditions, next_chain) = block_conditions(
                    &header,
                    &header_original,
                    chain.take().unwrap_or_default(),
                    body_start
                        .filter(|_| stack.len() == 1)
                        .map(|start| byte_offset(start)..byte_offset(segment_start)),
                );
                let exit = prior_exits
                    .arm(&stack, &header, &next_chain)
                    .or_else(|| other_exits::else_arm(&stack, &header, &conditions, &next_chain));
                closing_conditions.push(next_chain);
                body_start.get_or_insert(at + 1);
                let mut block = Block::new(conditions, switch);
                block.control = opens_control_block(&header);
                block.exit = exit;
                block.opened_at = at + 1;
                stack.push(block);
                segment_start = at + 1;
            }
            '}' if parens == 0 => {
                other_exits::drop_arm_left_by_label(&mut stack, &masked_chars[..at]);
                prior_exits.close(&mut stack, &masked_chars, segment_start..at);
                stack.pop()?;
                if let Some(parent) = stack.last_mut() {
                    parent.terminal = false;
                }
                chain = closing_conditions.pop().filter(|next| !next.is_empty());
                segment_start = at + 1;
            }
            _ => {}
        }
    }
    // A segment still open at the line start means the line continues a
    // statement or sits in an unbalanced scan; refuse rather than guess.
    if parens != 0 || stack.is_empty() {
        return None;
    }
    // A braceless `if (c)` / `else if (c)` / `else` head that directly
    // precedes the line makes the line that arm's one-statement body. Any
    // other text before the line (a loop head, a nested braceless `if`, a
    // continued expression) reads no extra condition, which only withdraws
    // exclusions.
    // A braceless head guards one statement, not a whole line: a line that
    // holds a second statement (`a = 1; b = 2;`) is left unguarded.
    // #21149: statements before the line that end at their line break are
    // read as the `;` branch reads them, and only the open text that
    // directly precedes the line (a braceless head) stays pending.
    if stack.last().is_none_or(|block| block.switch.is_none()) {
        let line_end = masked_chars[target..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(masked_chars.len(), |at| target + at);
        for piece in line_statements(&masked_chars[segment_start..line_end]) {
            let (start, end) = (segment_start + piece.start, segment_start + piece.end);
            if end > target {
                if start != segment_start {
                    chain = None;
                    segment_start = start.min(target);
                }
                break;
            }
            prior_exits.statement(&mut stack, &masked_chars, &original, start..end);
        }
    }
    let mut pending: String = masked_chars[segment_start..target].iter().collect();
    let mut pending_original: String = original[segment_start..target].iter().collect();
    if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
        // A label on the changed line itself opens a clause the scan has not
        // seen, so the clause in hand is not the line's.
        let line = masked.lines().nth(index).unwrap_or_default();
        if has_label_word(line) {
            return None;
        }
        let rest = absorb_clause(block, &pending, &pending_original);
        pending = pending[rest..].to_string();
        pending_original = pending_original[rest..].to_string();
    }
    // Only a braced loop is read (#17978): a braceless one keeps no entry
    // position to count its array at.
    let braceless_loop = for_of_parameter(&pending).is_some();
    if !pending.trim().is_empty() && !braceless_loop && is_one_statement(&masked, index) {
        let (conditions, _) = block_conditions(
            &pending,
            &pending_original,
            chain.take().unwrap_or_default(),
            None,
        );
        if !conditions.is_empty() {
            stack.push(Block::new(conditions, None));
        }
    }
    let prior = prior_exits.before(&stack, masked.lines().nth(index).unwrap_or_default());
    let conditions: Vec<GuardCondition> = prior
        .into_iter()
        .chain(stack)
        .flat_map(|block| {
            let case = block.case_cond.map(|text| GuardCondition {
                text,
                want: true,
                entry_prefix: None,
                early_exit: false,
                shown: None,
                counts_new_sets: false,
            });
            block.conditions.into_iter().chain(case)
        })
        .collect();
    (!conditions.is_empty()).then_some(conditions)
}

/// Heads [`last_statement_start`] finds at a line start.
const LINE_HEADS: [&str; 5] = ["if", "else", "for", "while", "switch"];
/// Words that leave the statement open at a line end, so the next line
/// continues it.
const OPEN_ENDS: [&str; 37] = [
    "const",
    "let",
    "var",
    "function",
    "class",
    "import",
    "export",
    "from",
    "type",
    "interface",
    "enum",
    "namespace",
    "declare",
    "abstract",
    "static",
    "get",
    "set",
    "extends",
    "implements",
    "as",
    "satisfies",
    "keyof",
    "else",
    "do",
    "throw",
    "typeof",
    "in",
    "of",
    "instanceof",
    "new",
    "void",
    "delete",
    "await",
    "yield",
    "case",
    "default",
    "async",
];
/// Heads whose `(...)` is followed by the statement they govern.
const PAREN_HEADS: [&str; 7] = ["if", "for", "while", "with", "switch", "catch", "await"];
/// How many lines back a head may start.
const HEAD_LINE_LIMIT: usize = 8;

/// #21149: where the last statement of `span` starts, when `span` holds
/// earlier statements that end at a line break and not at a semicolon.
/// Returns `span.start` (the whole span is one statement, as before) unless
/// the last lines of the span are a control head that begins its line and
/// balances its parentheses, and the text before it ends a statement: it
/// ends in a name, a number, a literal or `]`, or in the `)` of a call. A
/// keyword, an operator, a comma, a colon, an arrow, or the `)` of an `if`,
/// loop, `with`, `switch` or `catch` head leaves the statement open, and so
/// does anything unreadable; those keep the old reading, which reads no
/// condition.
fn last_statement_start(masked: &[char], span: std::ops::Range<usize>) -> usize {
    let whole = span.start;
    let Some(text) = masked.get(span.clone()) else {
        return whole;
    };
    let mut line_starts: Vec<usize> = text
        .iter()
        .enumerate()
        .filter(|(_, c)| **c == '\n')
        .map(|(at, _)| at + 1)
        .collect();
    line_starts.reverse();
    for start in line_starts.into_iter().take(HEAD_LINE_LIMIT) {
        let head: String = text[start..].iter().collect();
        let trimmed = head.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if !LINE_HEADS
            .iter()
            .any(|word| starts_with_word(trimmed, word))
        {
            continue;
        }
        let mut depth = 0usize;
        let mut balanced = true;
        for c in trimmed.chars() {
            match c {
                '(' => depth += 1,
                ')' => match depth.checked_sub(1) {
                    Some(next) => depth = next,
                    None => {
                        balanced = false;
                        break;
                    }
                },
                _ => {}
            }
        }
        if !balanced || depth != 0 {
            continue;
        }
        let before: String = text[..start].iter().collect();
        let before = before.trim_end();
        if before.trim().is_empty() {
            return whole;
        }
        if ends_statement(before) {
            return span.start + start;
        }
        // `if (a)` or `else` on the line above makes this head that arm's
        // body, so the statement starts further up. Anything else leaves
        // the span whole.
        if !continues_head(before) {
            return whole;
        }
    }
    whole
}

/// Whether masked text ends in `else` or in the `)` of an `if` head, so a
/// control head on the next line is the arm's one-statement body.
fn continues_head(before: &str) -> bool {
    if let Some(rest) = before.strip_suffix("else") {
        return !rest.ends_with(|c: char| is_identifier_char(c) || c == '.');
    }
    closing_callee(before) == Some("if")
}

/// Whether masked text ends in the keyword `return`, not in a member name
/// (`a.return`) or a longer identifier. JavaScript always ends the statement
/// at a line break there, whatever the next line starts with.
fn ends_in_bare_return(before: &str) -> bool {
    before.strip_suffix("return").is_some_and(|rest| {
        !rest.ends_with(|c: char| is_identifier_char(c) || c == '#')
            && !rest.trim_end().ends_with('.')
    })
}

/// The word before the `(` that the closing `)` of `before` matches.
fn closing_callee(before: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut open = None;
    for (at, c) in before.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    open = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let callee = before[..open?].trim_end();
    let word_start = callee
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_identifier_char(*c))
        .last()
        .map_or(callee.len(), |(at, _)| at);
    Some(&callee[word_start..])
}

/// #21149: the statements of `text` that end at a line break, as ranges
/// into `text`. A break splits only at bracket depth zero, where the text
/// so far ends a statement ([`ends_statement`]) and the next line starts
/// with a name that is not a binary keyword operator; a break after a bare
/// `return` ([`ends_in_bare_return`]) always splits. Every other break
/// stays inside its piece, so an unreadable run is one coarse piece.
fn line_statements(text: &[char]) -> Vec<std::ops::Range<usize>> {
    let mut pieces = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (at, c) in text.iter().enumerate() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '\n' if depth == 0 => {
                let before: String = text[start..at].iter().collect();
                let next: String = text[at + 1..]
                    .iter()
                    .skip_while(|c| c.is_whitespace())
                    .take_while(|c| is_identifier_char(**c))
                    .collect();
                let starts_name = next
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'));
                if ends_in_bare_return(before.trim_end())
                    || (starts_name
                        && !matches!(
                            next.as_str(),
                            "in" | "of" | "instanceof" | "as" | "satisfies" | "is" | "extends"
                        )
                        && ends_statement(before.trim_end()))
                {
                    pieces.push(start..at);
                    start = at + 1;
                }
            }
            _ => {}
        }
    }
    pieces.push(start..text.len());
    pieces
}

/// Whether masked text that ends at a line break ends a statement there.
fn ends_statement(before: &str) -> bool {
    let Some(last) = before.chars().next_back() else {
        return false;
    };
    if is_identifier_char(last) {
        let word_start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_identifier_char(*c))
            .last()
            .map_or(before.len(), |(at, _)| at);
        let word = &before[word_start..];
        // A member name (`a.in`) is a name, not a keyword.
        let member = before[..word_start].trim_end().ends_with('.');
        return member || !OPEN_ENDS.contains(&word);
    }
    match last {
        ']' | '\'' | '"' | '`' => true,
        // `foo()` and `a.b()` are calls; `(a, b)` alone, or a control
        // head, is not known to end a statement.
        ')' => closing_callee(before)
            .is_some_and(|word| !word.is_empty() && !PAREN_HEADS.contains(&word)),
        _ => false,
    }
}

/// One open `{ .. }` block while scanning toward the changed line.
struct Block {
    conditions: Vec<GuardCondition>,
    /// The identifier a `switch (d)` block dispatches on.
    switch: Option<String>,
    /// The previous clause of a switch cannot fall into the next label.
    terminal: bool,
    /// `d === label` for the clause the scan is in, when it is the only
    /// way in (a lone, reachable-only-by-dispatch `case` label).
    case_cond: Option<String>,
    /// The block's header is a control statement (`if`, a loop, `try`), so
    /// its body runs in place, in statement order.
    control: bool,
    /// The last statement read at this block's own level is a `return` or
    /// `throw`.
    exits: bool,
    /// For the arm of a plain first-level `if`: what a call needs to get
    /// past it should the arm always exit.
    exit: Option<Vec<GuardCondition>>,
    /// Where the text after the block's `{` starts.
    opened_at: usize,
    /// For a first-level `switch`: what a call needs to get past the clauses
    /// that always exit.
    clause_exits: Vec<GuardCondition>,
}
impl Block {
    fn new(conditions: Vec<GuardCondition>, switch: Option<String>) -> Self {
        Block {
            conditions,
            switch,
            terminal: true,
            case_cond: None,
            control: false,
            exits: false,
            exit: None,
            opened_at: 0,
            clause_exits: Vec::new(),
        }
    }
}

/// Whether a block header opens a control statement's body.
fn opens_control_block(masked_header: &str) -> bool {
    let header = masked_header.trim();
    let (header, _) = unlabeled_head(header, header);
    [
        "if", "else", "for", "while", "do", "try", "catch", "finally", "switch",
    ]
    .iter()
    .any(|word| starts_with_word(header, word))
}

fn starts_exit(statement: &str) -> bool {
    let statement = statement.trim_start();
    starts_with_word(statement, "return") || starts_with_word(statement, "throw")
}

/// First-level `if` arms before the changed line that always return or
/// throw (#17978): `if (p < 10) { return a; }` and `if (p < 10) return a;`.
/// Only a plain `if` directly in the function body is read, and only when
/// the last statement of its arm, at the arm's own level, is a `return` or
/// `throw`. An `else` arm and a `switch` clause are read in `other_exits`.
/// An arm that ends in a nested block or an object literal, and a guard
/// inside a loop or `try`, are not read, which keeps the verdict.
#[derive(Default)]
struct PriorExits {
    conditions: Vec<GuardCondition>,
}

impl PriorExits {
    /// A `;` closed the statement in `span`.
    fn statement(
        &mut self,
        stack: &mut [Block],
        masked: &[char],
        original: &[char],
        span: std::ops::Range<usize>,
    ) {
        let depth = stack.len();
        let Some(block) = stack.last_mut() else {
            return;
        };
        // Only the last statement of the span ends at the `;` (#23209).
        let span = other_exits::last_piece(masked, span);
        let statement: String = masked[span.clone()].iter().collect();
        block.exits = starts_exit(&statement);
        if depth != 1 || block.switch.is_some() {
            return;
        }
        // Braceless: `if (c) return a;` directly in the function body.
        let text: String = original[span].iter().collect();
        let lead = statement.len() - statement.trim_start().len();
        let Some(rest) = statement[lead..]
            .strip_prefix("if")
            .filter(|rest| !rest.starts_with(is_identifier_char))
        else {
            return;
        };
        let open = statement.len() - rest.trim_start().len();
        if !statement[open..].starts_with('(') {
            return;
        }
        let mut level = 0usize;
        let mut close = None;
        for (at, c) in statement[open..].char_indices() {
            match c {
                '(' => level += 1,
                ')' => {
                    level = level.saturating_sub(1);
                    if level == 0 {
                        close = Some(open + at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return;
        };
        if !starts_exit(&statement[close + 1..]) || statement.len() != text.len() {
            return;
        }
        let condition = strip_comments(text[open + 1..close].trim())
            .trim()
            .to_string();
        if !condition.is_empty() {
            self.conditions.push(GuardCondition {
                text: condition,
                want: false,
                entry_prefix: None,
                early_exit: true,
                shown: None,
                counts_new_sets: false,
            });
        }
    }

    /// What a call needs to get past the arm `header` opens, when `header`
    /// is a plain `if` directly in the function body.
    /// A labeled `if` is not read: `break label` leaves its arm for the
    /// statement after it, even when the arm ends in a `return`.
    fn arm(
        &self,
        stack: &[Block],
        masked_header: &str,
        next_chain: &[GuardCondition],
    ) -> Option<Vec<GuardCondition>> {
        let plain_if = starts_with_word(masked_header.trim(), "if");
        (stack.len() == 1 && stack[0].switch.is_none() && plain_if && next_chain.len() == 1)
            .then(|| next_chain.to_vec())
    }

    /// A `}` closes the innermost block; `span` is the text since its last
    /// statement ended (a final statement written without `;`).
    fn close(&mut self, stack: &mut [Block], masked: &[char], span: std::ops::Range<usize>) {
        let Some(block) = stack.last_mut() else {
            return;
        };
        // #21149: statements may end at their line breaks. Only `span`, the
        // text since the block's last `;`, `{` or `}`, is read here: the arm
        // exits when any of its pieces starts with `return` or `throw`, so
        // `return` then `null` on the next line exits (#21961), while
        // `return; x` does not. A conditional one (`if (c)` then `return`)
        // stays one piece that starts with its head. JSX text is blank in
        // `masked`, so a `return` written there is no piece.
        let tail = &masked[span];
        let pieces: Vec<String> = line_statements(tail)
            .into_iter()
            .map(|piece| tail[piece].iter().collect::<String>())
            .filter(|piece| !piece.trim().is_empty())
            .collect();
        if !pieces.is_empty() {
            block.exits = pieces.iter().any(|piece| starts_exit(piece));
        }
        if block.exits
            && let Some(conditions) = block.exit.take()
        {
            self.conditions
                .extend(conditions.into_iter().map(|condition| GuardCondition {
                    early_exit: true,
                    ..condition
                }));
        }
        self.conditions.append(&mut block.clause_exits);
        let depth = stack.len();
        if let Some(parent) = depth.checked_sub(2).and_then(|at| stack.get_mut(at)) {
            parent.exits = false;
        }
    }

    /// The exits a call must get past to run the changed line: none when the
    /// line is not in the body's own statement order (a nested function, or
    /// a hoisted declaration on the line itself).
    fn before(self, stack: &[Block], masked_line: &str) -> Option<Block> {
        let in_order = stack.iter().skip(1).all(|block| block.control);
        (in_order && !contains_word(masked_line, "function") && !self.conditions.is_empty())
            .then(|| Block::new(self.conditions, None))
    }
}

/// `d` for a block header `switch (d)` whose discriminant is one identifier.
fn switch_discriminant(masked: &str, original: &str) -> Option<String> {
    let lead = masked.len() - masked.trim_start().len();
    let trimmed = masked.trim();
    // The enclosing scan hands in same-span ASCII text; `.get` keeps a
    // future mismatched caller from slicing out of bounds.
    let original_trimmed = original.get(lead..lead + trimmed.len())?;
    let (body, body_original) = unlabeled_head(trimmed, original_trimmed);
    let rest = body.strip_prefix("switch")?;
    if rest.starts_with(is_identifier_char) {
        return None;
    }
    let open = body.find('(')?;
    let close = body.rfind(')')?;
    if !body["switch".len()..open].trim().is_empty() || !body[close + 1..].trim().is_empty() {
        return None;
    }
    let name = body_original[open + 1..close].trim();
    (!name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(is_identifier_char))
    .then(|| name.to_string())
}

/// Read the `case X:` / `default:` labels that open `masked` (with `original`
/// the same span), set the switch block's clause condition, and return the
/// byte offset where the clause's statements begin. A lone `case` label with
/// a literal value, reached only after a clause that cannot fall through,
/// sets `d === value`; anything else clears it.
fn absorb_clause(block: &mut Block, masked: &str, original: &str) -> usize {
    let mut at = 0usize;
    let (mut labels, mut bad, mut value) = (0usize, false, None::<String>);
    loop {
        let skip = masked[at..].len() - masked[at..].trim_start().len();
        let start = at + skip;
        let word = if starts_with_word(&masked[start..], "case") {
            "case"
        } else if starts_with_word(&masked[start..], "default") {
            "default"
        } else {
            break;
        };
        let Some(colon) = masked[start + word.len()..].find(':') else {
            bad = true;
            break;
        };
        let colon = start + word.len() + colon;
        labels += 1;
        if word == "case" {
            if masked[start + 4..colon].contains('?') {
                bad = true;
            }
            value = Some(original[start + 4..colon].trim().to_string());
        } else {
            value = None;
        }
        at = colon + 1;
    }
    // Without `;` several clauses share one segment (`case 'a': foo() case
    // 'b': bar()`); a label past the first statement opens a clause this scan
    // cannot place, so nothing is known about the clause in hand.
    if has_label_word(&masked[at..]) {
        block.case_cond = None;
        block.terminal = false;
        return at;
    }
    if labels == 0 {
        return 0;
    }
    block.case_cond = match (&block.switch, labels, bad, block.terminal, value) {
        (Some(d), 1, false, true, Some(value)) if is_literal_label(&value) => {
            Some(format!("{d} === {value}"))
        }
        _ => None,
    };
    block.terminal = false;
    at
}

fn has_label_word(text: &str) -> bool {
    contains_word(text, "case") || contains_word(text, "default")
}

fn is_literal_label(text: &str) -> bool {
    let quoted = |q: char| {
        text.len() >= 2
            && text.starts_with(q)
            && text.ends_with(q)
            && !text[1..text.len() - 1].contains([q, '\\'])
    };
    quoted('\'')
        || quoted('"')
        || (!text.is_empty()
            && text
                .trim_start_matches('-')
                .chars()
                .all(|c| c.is_ascii_digit())
            && !text.trim_start_matches('-').is_empty())
}

/// Whether a clause's last statement leaves the switch or loop, so the next
/// label is not entered by falling through.
fn ends_clause(statement: &str) -> bool {
    ["break", "return", "throw", "continue"]
        .iter()
        .any(|word| starts_with_word(statement, word))
}

fn starts_with_word(text: &str, word: &str) -> bool {
    text.strip_prefix(word)
        .is_some_and(|rest| !rest.starts_with(is_identifier_char))
}

/// Control heads a statement label may precede (`out: if (vip) {`).
const LABELED_HEADS: [&str; 6] = ["if", "for", "while", "do", "switch", "try"];

/// The head after a leading `label:` in `masked`/`original` (the same span,
/// so a byte cut in one indexes the other), when the label precedes a control
/// head; otherwise the inputs unchanged. A label on anything else (a plain
/// block, an expression) names no guard and keeps its text.
fn unlabeled_head<'a>(masked: &'a str, original: &'a str) -> (&'a str, &'a str) {
    if masked.len() != original.len() {
        return (masked, original);
    }
    let name_len = masked
        .bytes()
        .take_while(|b| (b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_' || *b == b'$')
        .count();
    if name_len == 0 {
        return (masked, original);
    }
    let Some(after_colon) = masked[name_len..]
        .trim_start()
        .strip_prefix(':')
        .filter(|rest| !rest.starts_with(':'))
    else {
        return (masked, original);
    };
    let head = after_colon.trim_start();
    if !LABELED_HEADS
        .iter()
        .any(|word| starts_with_word(head, word))
    {
        return (masked, original);
    }
    let cut = masked.len() - head.len();
    // Callers hand in ASCII spans, so `cut` is a boundary in both; keep the
    // invariant local so a future caller cannot slice mid-character.
    if !original.is_char_boundary(cut) {
        return (masked, original);
    }
    (head, &original[cut..])
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        !text[..at].ends_with(is_identifier_char)
            && !text[at + word.len()..].starts_with(is_identifier_char)
    })
}

/// Whether the masked line at `index` holds at most one statement: no `;`
/// outside parentheses other than a final one.
fn is_one_statement(masked: &str, index: usize) -> bool {
    let Some(line) = masked.lines().nth(index) else {
        return false;
    };
    let line = line.trim();
    let body = line.strip_suffix(';').unwrap_or(line);
    let mut parens = 0usize;
    for c in body.chars() {
        match c {
            '(' | '[' | '{' => parens += 1,
            ')' | ']' | '}' => parens = parens.saturating_sub(1),
            ';' if parens == 0 => return false,
            _ => {}
        }
    }
    true
}

/// The conditions a block with `header` needs, and the chain a directly
/// following `else` inherits. `masked` and `original` are the same span
/// (equal length, ASCII), so offsets read in one index the other.
fn block_conditions(
    masked: &str,
    original: &str,
    inherited: Vec<GuardCondition>,
    entry_prefix: Option<std::ops::Range<usize>>,
) -> (Vec<GuardCondition>, Vec<GuardCondition>) {
    let none = (Vec::new(), Vec::new());
    let lead = masked.len() - masked.trim_start().len();
    let body_masked = masked[lead..].trim_end();
    let body_original = &original[lead..lead + body_masked.len()];
    // A label before the head (`out: if (vip) {`) names the statement, not
    // a guard part (#20152 case 4).
    let (body_masked, body_original) = unlabeled_head(body_masked, body_original);
    // Drop `keyword` and following whitespace from both spans.
    let mut m = body_masked;
    let mut o = body_original;
    let mut is_else = false;
    if let Some(rest) = m.strip_prefix("else")
        && !rest.starts_with(is_identifier_char)
    {
        is_else = true;
        let cut = m.len() - rest.trim_start().len();
        m = &m[cut..];
        o = &o[cut..];
        if m.is_empty() {
            return (inherited, Vec::new());
        }
    }
    if !is_else && let Some(iterated) = for_of_parameter(m) {
        // The loop is the whole statement: nothing executable precedes it.
        let entry_prefix =
            entry_prefix.filter(|_| strip_comments(&original[..lead]).trim().is_empty());
        let head = GuardCondition {
            text: format!("{iterated}.length > 0"),
            want: true,
            entry_prefix,
            early_exit: false,
            shown: Some(strip_comments(o).trim().to_string()),
            counts_new_sets: false,
        };
        return (vec![head], Vec::new());
    }
    let Some(after) = m.strip_prefix("if") else {
        return none;
    };
    if after.starts_with(is_identifier_char) {
        return none;
    }
    let cut = m.len() - after.trim_start().len();
    let m = &m[cut..];
    let o = &o[cut..];
    if !m.starts_with('(') {
        return none;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in m.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return none;
    };
    let condition = strip_comments(o[1..close].trim()).trim().to_string();
    if condition.is_empty() {
        return none;
    }
    // #20152: a braced `for...of` that is the one statement of a braceless
    // `if` (`if (xs) for (const x of xs) { ... }`) needs both the `if`
    // condition and the loop's length test. Any other trailing text after
    // the `if` head is not read.
    let rest_masked = m[close + 1..].trim();
    let loop_head = if rest_masked.is_empty() {
        None
    } else {
        match for_of_parameter(rest_masked) {
            Some(iterated) => Some((
                iterated.to_string(),
                strip_comments(o[close + 1..].trim()).trim().to_string(),
            )),
            None => return none,
        }
    };
    let mut needs = if is_else { inherited } else { Vec::new() };
    let mut next = needs.clone();
    // Masked literals must not hide a preceding executable expression.
    let entry_prefix =
        entry_prefix.filter(|_| !is_else && strip_comments(&original[..lead]).trim().is_empty());
    needs.push(GuardCondition {
        text: condition.clone(),
        want: true,
        entry_prefix: entry_prefix.clone(),
        early_exit: false,
        shown: None,
        counts_new_sets: false,
    });
    next.push(GuardCondition {
        text: condition,
        want: false,
        entry_prefix: entry_prefix.clone(),
        early_exit: false,
        shown: None,
        counts_new_sets: false,
    });
    if let Some((iterated, shown)) = loop_head {
        needs.push(GuardCondition {
            text: format!("{iterated}.length > 0"),
            want: true,
            entry_prefix,
            early_exit: false,
            shown: Some(shown),
            counts_new_sets: false,
        });
    }
    (needs, next)
}

/// #17978: `xs` for a block head `for (const x of xs)` whose loop variable
/// and iterated value are plain identifiers. The body runs once per element,
/// so it runs at all only when `xs.length > 0`; that test is evaluated like
/// a written one, which reads only an array literal argument at entry. A
/// destructuring pattern, `for await`, `for .. in` and any computed iterable
/// give `None`.
fn for_of_parameter(masked_head: &str) -> Option<&str> {
    let rest = masked_head.trim().strip_prefix("for")?.trim_start();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    let mut words = inner.split_whitespace();
    let (keyword, variable, of, iterated) =
        (words.next()?, words.next()?, words.next()?, words.next()?);
    let plain = matches!(keyword, "const" | "let")
        && of == "of"
        && words.next().is_none()
        && is_plain_identifier(variable)
        && is_plain_identifier(iterated)
        && variable != iterated;
    plain.then_some(iterated)
}

fn is_identifier_char(c: char) -> bool {
    crate::analysis::is_name_letter(c) || c == '_' || c == '$'
}

/// Remove `//` and `/* */` comments (outside quotes) from condition text.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut at = 0usize;
    while at < chars.len() {
        let c = chars[at];
        if let Some(open) = quote {
            out.push(c);
            if c == '\\' && at + 1 < chars.len() {
                out.push(chars[at + 1]);
                at += 1;
            } else if c == open {
                quote = None;
            }
        } else if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
            out.push(c);
        } else if c == '/' && chars.get(at + 1) == Some(&'/') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
            continue;
        } else if c == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            // A block comment holding a line break ends a statement the way
            // the line break does, so the break is kept.
            let mut broke = false;
            while at + 1 < chars.len() && !(chars[at] == '*' && chars[at + 1] == '/') {
                broke |= chars[at] == '\n';
                at += 1;
            }
            at += 2;
            out.push(if broke { '\n' } else { ' ' });
            continue;
        } else {
            out.push(c);
        }
        at += 1;
    }
    out
}

/// Whether the owner's body declares a method, getter or nested function
/// (`run(coupon) { .. }`): its parameters can shadow the owner's, so a guard
/// condition naming one is not about the owner's parameter.
fn body_declares_methods(owner_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    let chars: Vec<char> = masked.chars().collect();
    // Skip the owner's own header: the first `{` at paren depth 0.
    let mut parens = 0usize;
    let mut start = None;
    for (at, c) in chars.iter().enumerate() {
        match c {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            '{' if parens == 0 => {
                start = Some(at + 1);
                break;
            }
            _ => {}
        }
    }
    let Some(start) = start else {
        return true;
    };
    let mut at = start;
    while at < chars.len() {
        if chars[at] == ')' {
            let mut next = at + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if opens_body_after_paren(&chars, next) {
                // Walk back to the matching `(` and the word before it.
                let mut depth = 0usize;
                let mut open = None;
                for k in (start..=at).rev() {
                    match chars[k] {
                        ')' => depth += 1,
                        '(' => {
                            depth -= 1;
                            if depth == 0 {
                                open = Some(k);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(open) = open else {
                    return true;
                };
                let mut k = open;
                while k > start && chars[k - 1].is_whitespace() {
                    k -= 1;
                }
                let stop = k;
                while k > start && is_identifier_char(chars[k - 1]) {
                    k -= 1;
                }
                let word: String = chars[k..stop].iter().collect();
                if !matches!(word.as_str(), "if" | "for" | "while" | "switch" | "catch") {
                    return true;
                }
            }
        }
        at += 1;
    }
    false
}

/// Whether a body `{` follows the `)` that ends just before `next`: directly,
/// or after a `: ReturnType` annotation (`run(c: string): () => void {`). The
/// annotation is scanned structurally with paren, bracket and angle depth: a
/// `{` at depth 0 before a `;`, a `}` or an unmatched `)` opens the body. A
/// ternary arm such as `c ? f(x) : {..}` is over-refused, which is safe.
fn opens_body_after_paren(chars: &[char], next: usize) -> bool {
    match chars.get(next) {
        Some('{') => true,
        Some(':') => {
            let (mut parens, mut brackets, mut angles) = (0usize, 0usize, 0usize);
            let mut at = next + 1;
            while at < chars.len() {
                let c = chars[at];
                // `=>` in a function type is not a closing angle bracket.
                if c == '=' && chars.get(at + 1) == Some(&'>') {
                    at += 2;
                    continue;
                }
                let nested = parens + brackets + angles > 0;
                match c {
                    '(' => parens += 1,
                    ')' if parens == 0 => return false,
                    ')' => parens -= 1,
                    '[' => brackets += 1,
                    ']' => brackets = brackets.saturating_sub(1),
                    '<' => angles += 1,
                    '>' => angles = angles.saturating_sub(1),
                    '{' if !nested => return true,
                    ';' | '}' if !nested => return false,
                    _ => {}
                }
                at += 1;
            }
            false
        }
        _ => false,
    }
}

/// What the owner's parameter list shows: per parameter, whether it has a
/// default. `None` when the list cannot be read against `params`.
pub(crate) fn parameter_defaults(owner_source: &str, params: &[String]) -> Option<Vec<bool>> {
    let parts = parameter_texts(owner_source, params)?;
    Some(
        parts
            .iter()
            .map(|(part, _)| default_offset(part).is_some())
            .collect(),
    )
}

/// Per parameter, the text of its default as written. `None` when the list
/// cannot be read against `params`.
pub(crate) fn parameter_default_texts(
    owner_source: &str,
    params: &[String],
) -> Option<Vec<Option<String>>> {
    parameter_texts(owner_source, params)?
        .iter()
        .map(|(part, start)| {
            let Some(offset) = default_offset(part) else {
                return Some(None);
            };
            let default = owner_source.get(start + offset + 1..start + part.len())?;
            Some(Some(default.trim().to_string()))
        })
        .collect()
}

/// Per parameter, the type its signature declares (`d?: string | null` reads
/// `string | null`), with literals and comments blanked. `None` when the list
/// cannot be read against `params`.
pub(crate) fn parameter_annotations(
    owner_source: &str,
    params: &[String],
) -> Option<Vec<Option<String>>> {
    let parts = parameter_texts(owner_source, params)?;
    Some(
        parts
            .iter()
            .zip(params)
            .map(|((part, _), name)| {
                let head = &part[..default_offset(part).unwrap_or(part.len())];
                let rest = head.get(name.len()..)?.trim_start();
                let rest = rest.strip_prefix('?').unwrap_or(rest).trim_start();
                Some(rest.strip_prefix(':')?.trim().to_string())
            })
            .collect(),
    )
}

/// Where a parameter's default `= v` starts; `=>` inside a type is not one.
fn default_offset(part: &str) -> Option<usize> {
    part.match_indices('=').map(|(at, _)| at).find(|at| {
        let after = &part[at + 1..];
        !after.starts_with(['>', '=']) && !part[..*at].ends_with(['=', '!'])
    })
}

/// The text of each parameter in the owner's list, trimmed, with literals and
/// comments blanked, and the byte where it starts in the owner text. `None`
/// when the names are not `params` in order.
fn parameter_texts(owner_source: &str, params: &[String]) -> Option<Vec<(String, usize)>> {
    let masked = super::classifier::ts_mask_keeping_byte_offsets(owner_source);
    let open = masked.find('(')?;
    let mut depth = 0usize;
    let mut end = None;
    for (at, c) in masked[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let list = &masked[open + 1..end];
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push((&list[start..at], start));
                start = at + 1;
            }
            _ => {}
        }
    }
    if !list[start..].trim().is_empty() {
        parts.push((&list[start..], start));
    }
    if parts.len() != params.len() {
        return None;
    }
    let mut texts = Vec::new();
    for ((part, start), name) in parts.into_iter().zip(params) {
        // `private readonly n: number` of a constructor declares `n: number`.
        let declared = without_parameter_modifiers(part);
        let at = open + 1 + start + (part.len() - declared.len());
        let part = declared.trim_end();
        let ident: String = part
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if ident != *name {
            return None;
        }
        texts.push((part.to_string(), at));
    }
    Some(texts)
}

/// A written parameter from its name on.
fn without_parameter_modifiers(part: &str) -> &str {
    let mut rest = part.trim_start();
    while let Some(next) = ["public", "private", "protected", "readonly", "override"]
        .iter()
        .find_map(|modifier| rest.strip_prefix(modifier))
        .filter(|next| {
            next.starts_with(char::is_whitespace)
                && next.trim_start().starts_with(is_identifier_char)
        })
    {
        rest = next.trim_start();
    }
    rest
}

/// How a destructured property gets its value when the call omits it.
#[derive(Clone, Debug, PartialEq)]
enum PropDefault {
    /// No default: the binding is `undefined`.
    Absent,
    Literal(Lit),
    /// A default the reader cannot evaluate (`Infinity`, another binding).
    Unknown,
}

#[derive(Clone, Debug)]
struct OptionProp {
    key: String,
    local: String,
    default: PropDefault,
}

/// A destructured options parameter, `{ a, b = 1, c: d } = {}`: the local
/// bindings it introduces and the literal object a call must pass to set them.
#[derive(Clone, Debug)]
pub(crate) struct OptionsParameter {
    index: usize,
    /// The whole parameter defaults to `{}`, so an omitted argument is legal.
    empty_default: bool,
    props: Vec<OptionProp>,
}

impl OptionsParameter {
    /// `local`'s value for a call whose argument at this position is
    /// `argument` (`None` when omitted); `None` when it cannot be read.
    fn value_of(&self, prop: &OptionProp, argument: Option<&str>) -> Option<Lit> {
        let supplied = match argument.map(str::trim) {
            // Omitted or explicit `undefined` applies the `= {}` default;
            // without one, destructuring throws and nothing is known.
            None | Some("undefined") => {
                if !self.empty_default {
                    return None;
                }
                None
            }
            Some(text) => object_property(text, &prop.key)?,
        };
        match supplied {
            Some(literal) if literal != Lit::Undef => Some(literal),
            // A missing key and an explicit `undefined` both apply the default.
            _ => match &prop.default {
                PropDefault::Absent => Some(Lit::Undef),
                PropDefault::Literal(literal) => Some(literal.clone()),
                PropDefault::Unknown => None,
            },
        }
    }
}

/// The owner's parameter list when it holds a destructured options object:
/// per-position plain names (empty for an options position) and default
/// flags, plus the options parameters. `None` for anything it cannot read
/// exactly (rest, nested defaults it cannot place, type annotations beyond a
/// plain name, decorators), or when no parameter is destructured.
pub(crate) struct ParameterShapes {
    pub(crate) names: Vec<String>,
    pub(crate) defaults: Vec<bool>,
    pub(crate) options: Vec<OptionsParameter>,
}

pub(crate) fn parameter_shapes(owner_source: &str) -> Option<ParameterShapes> {
    let masked = super::classifier::ts_mask_keeping_byte_offsets(owner_source);
    // Offsets found in the mask are read from the source below.
    if masked.len() != owner_source.len() {
        return None;
    }
    let open = masked.find('(')?;
    // A decorator or a call before the parameter list is not the header.
    if !header_prefix_is_binding(&masked[..open]) {
        return None;
    }
    let ranges = parameter_part_ranges(&masked, open)?;
    let after_list = ranges.close + 1;
    let chars: Vec<char> = masked[after_list..].chars().collect();
    let mut next = 0usize;
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    let arrow = chars.get(next) == Some(&'=') && chars.get(next + 1) == Some(&'>');
    if !arrow && !opens_body_after_paren(&chars, next) {
        return None;
    }
    let mut shapes = ParameterShapes {
        names: Vec::new(),
        defaults: Vec::new(),
        options: Vec::new(),
    };
    for (index, (start, end)) in ranges.parts.iter().enumerate() {
        let part = owner_source[*start..*end].trim();
        if part.starts_with("...") {
            return None;
        }
        // A `this` parameter is erased from the call's positional arguments.
        if part.starts_with("this") && !part["this".len()..].starts_with(is_identifier_char) {
            return None;
        }
        if part.starts_with('{') {
            shapes.options.push(options_parameter(part, index)?);
            shapes.names.push(String::new());
            shapes.defaults.push(true);
            continue;
        }
        let ident: String = part
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if ident.is_empty() || ident.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        shapes.defaults.push(part_has_default(part));
        shapes.names.push(ident);
    }
    (!shapes.options.is_empty()).then_some(shapes)
}

/// `const f = async (` / `export default async function f(` style prefixes:
/// words, `=`, `*`, `<generics>` and `export`, with no call, decorator or
/// block before the parameter list.
fn header_prefix_is_binding(prefix: &str) -> bool {
    !prefix.contains(['@', ';', '{', '(', ')'])
}

struct ParameterRanges {
    /// Byte index of the `)` that closes the list.
    close: usize,
    /// Byte ranges of each top-level parameter within the source.
    parts: Vec<(usize, usize)>,
}

/// Split the parenthesized list that opens at `open` into parameter ranges.
fn parameter_part_ranges(masked: &str, open: usize) -> Option<ParameterRanges> {
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in masked[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(open + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let list_start = open + 1;
    let list = &masked[list_start..close];
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut previous = ' ';
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            // The `>` of an `=>` inside a type does not close an angle.
            '>' if previous == '=' => {}
            ')' | ']' | '}' | '>' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                parts.push((list_start + start, list_start + at));
                start = at + 1;
            }
            _ => {}
        }
        previous = c;
    }
    if depth != 0 {
        return None;
    }
    if !list[start..].trim().is_empty() {
        parts.push((list_start + start, list_start + list.len()));
    }
    Some(ParameterRanges { close, parts })
}

/// A default `= v` after the optional annotation; `=>` inside a type is not
/// one.
fn part_has_default(part: &str) -> bool {
    part.match_indices('=').any(|(at, _)| {
        let after = &part[at + 1..];
        !after.starts_with(['>', '=']) && !part[..at].ends_with(['=', '!'])
    })
}

/// Parse `{ a, b = 1, c: d = 2 } = {}` (optionally `: Name` annotated).
fn options_parameter(part: &str, index: usize) -> Option<OptionsParameter> {
    let mut depth = 0usize;
    let mut close = None;
    let mut quote: Option<char> = None;
    for (at, c) in part.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let mut rest = part[close + 1..].trim();
    if let Some(annotation) = rest.strip_prefix(':') {
        let name_len = annotation
            .trim_start()
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .count();
        if name_len == 0 {
            return None;
        }
        let annotation = annotation.trim_start();
        rest = annotation[name_len..].trim();
    }
    let empty_default = match rest {
        "" => false,
        _ => {
            let value = rest.strip_prefix('=')?;
            if value.trim() != "{}" {
                return None;
            }
            true
        }
    };
    let body = &part[1..close];
    let items: Vec<&str> = match split_top_level(body, ",") {
        Some(items) => items,
        None => vec![body],
    };
    let mut props: Vec<OptionProp> = Vec::new();
    for item in items {
        let item = item.trim();
        if item.is_empty() || item.starts_with("...") {
            continue;
        }
        let key: String = item
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if key.is_empty() || key.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let after = item[key.len()..].trim();
        let (local, default_text) = if after.is_empty() {
            (key.clone(), None)
        } else if let Some(default) = after.strip_prefix('=').filter(|d| !d.starts_with('=')) {
            (key.clone(), Some(default))
        } else {
            let renamed = after.strip_prefix(':')?;
            let renamed = renamed.trim();
            if renamed.starts_with(['{', '[']) {
                // A nested pattern introduces bindings this reader leaves
                // unreadable.
                continue;
            }
            let local: String = renamed
                .chars()
                .take_while(|c| is_identifier_char(*c))
                .collect();
            if local.is_empty() || local.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            let tail = renamed[local.len()..].trim();
            if tail.is_empty() {
                (local, None)
            } else {
                let default = tail.strip_prefix('=').filter(|d| !d.starts_with('='))?;
                (local, Some(default))
            }
        };
        if props.iter().any(|prop| prop.local == local) {
            return None;
        }
        let default = match default_text {
            None => PropDefault::Absent,
            Some(text) => match parse_literal(text) {
                Some(literal) => PropDefault::Literal(literal),
                // A later default can write an earlier binding.
                None if default_may_assign(text) => return None,
                None => PropDefault::Unknown,
            },
        };
        props.push(OptionProp {
            key,
            local,
            default,
        });
    }
    Some(OptionsParameter {
        index,
        empty_default,
        props,
    })
}

/// Whether a default expression could assign a binding (`x = v`, `x += v`,
/// `x++`); comparison operators and `=>` do not.
fn default_may_assign(text: &str) -> bool {
    if text.contains("++") || text.contains("--") {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    chars.iter().enumerate().any(|(at, c)| {
        *c == '='
            && chars.get(at + 1) != Some(&'=')
            && chars.get(at + 1) != Some(&'>')
            && !matches!(
                at.checked_sub(1).and_then(|before| chars.get(before)),
                Some('=' | '!' | '<' | '>')
            )
    })
}

/// `Object.prototype` members a destructuring default reads through the
/// prototype when the literal has no own key.
pub(super) const INHERITED_KEYS: [&str; 12] = [
    "constructor",
    "toString",
    "toLocaleString",
    "valueOf",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// The literal a test writes for `key` in an object-literal argument:
/// `Some(None)` when the key is absent, `Some(Some(v))` when set to the
/// literal `v`, and `None` when the argument is not a plain object literal or
/// the key's value cannot be read (a spread, computed key, accessor, method,
/// duplicate or non-literal value could set it).
fn object_property(text: &str, key: &str) -> Option<Option<Lit>> {
    match object_property_text(text, key)? {
        Some(value) => parse_literal(value).map(Some),
        None => Some(None),
    }
}

/// The value text a plain object literal writes for `key`, with the same
/// refusals as [`object_property`] but any value expression.
pub(super) fn object_property_text<'a>(text: &'a str, key: &str) -> Option<Option<&'a str>> {
    if INHERITED_KEYS.contains(&key) {
        return None;
    }
    let text = text.trim();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    // `{ a } + { b }`-style text is not one literal.
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if depth != 0 || quote.is_some() {
        return None;
    }
    let entries: Vec<&str> = match split_top_level(inner, ",") {
        Some(entries) => entries,
        None => vec![inner],
    };
    let mut found: Option<Option<&str>> = None;
    for entry in entries {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with("...") || entry.starts_with('[') {
            return None;
        }
        let (name, rest) =
            if let Some(quote) = entry.chars().next().filter(|c| matches!(c, '\'' | '"')) {
                let close = entry[1..].find(quote)? + 1;
                // An escaped key is not compared raw.
                if entry[1..close].contains('\\') {
                    return None;
                }
                (entry[1..close].to_string(), entry[close + 1..].trim())
            } else {
                let name: String = entry
                    .chars()
                    .take_while(|c| is_identifier_char(*c))
                    .collect();
                if name.is_empty() {
                    return None;
                }
                let rest = entry[name.len()..].trim();
                (name, rest)
            };
        let value = if rest.is_empty() {
            // Shorthand `{ key }`: the value is another binding.
            None
        } else {
            // A method, getter or setter (`get key() {}`, `key() {}`)
            // has no value prefix and stays unreadable.
            Some(rest.strip_prefix(':')?)
        };
        // `__proto__: v` sets the prototype, not a property.
        if name == "__proto__" {
            return None;
        }
        if name != key {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(Some(value?));
    }
    Some(found.unwrap_or(None))
}

/// The runtime shape of one explicit own data property of a plain object
/// literal argument. An absent key (which an inherited property could
/// answer), a computed key, accessor, spread or an identifier named
/// `undefined` cannot supply this call's value.
fn own_property_shape(argument: &str, key: &str) -> Option<Shape> {
    if !is_plain_identifier(key) {
        return None;
    }
    let value = object_property_text(argument, key)??;
    match parse_literal(value) {
        Some(Lit::Undef) => None,
        Some(literal) => Some(Shape::Prim(literal)),
        None => argument_shape(value),
    }
}

/// Locals that the statements before a function body's first-level guard
/// bind from a parameter's own property. Only built when every one of those
/// statements is a `const`/`let` declaration that calls, writes and
/// rebinds nothing, so at the guard each parameter still holds its argument.
#[derive(Debug, Default)]
struct EntryScope {
    /// `(local, param, key)` for `const local = param.key`,
    /// `const local = param && param.key` and `const { key: local } = param`.
    derived: Vec<(String, String, String)>,
    /// Every other name the statements declare.
    other: Vec<String>,
    /// From [`GuardCondition::counting_new_sets`].
    counts_new_sets: bool,
}

impl EntryScope {
    /// Read `prefix`, the statements before the guard; `None` when any
    /// statement is not a declaration of that inert form.
    fn read(prefix: &str, params: &[String]) -> Option<Self> {
        let text = strip_comments(prefix);
        let mut scope = Self::default();
        let statements = split_top_level(&text, ";").unwrap_or_else(|| vec![text.as_str()]);
        // #21149: a statement may also end at its line break. Each such
        // piece must be an inert declaration of its own, so a write on the
        // next line is never read as part of a declaration above it.
        let statements: Vec<String> = statements
            .into_iter()
            .flat_map(|statement| {
                let chars: Vec<char> = statement.chars().collect();
                line_statements(&chars)
                    .into_iter()
                    .map(|piece| chars[piece].iter().collect::<String>())
                    .collect::<Vec<_>>()
            })
            .collect();
        for statement in &statements {
            let statement = statement.trim();
            if statement.is_empty() {
                continue;
            }
            let declarators = ["const", "let"]
                .into_iter()
                .find_map(|keyword| statement.strip_prefix(keyword))
                .filter(|rest| rest.starts_with(char::is_whitespace))?;
            for declarator in split_top_level(declarators, ",").unwrap_or_else(|| vec![declarators])
            {
                scope.declare(declarator.trim(), params)?;
            }
        }
        Some(scope)
    }

    fn declare(&mut self, declarator: &str, params: &[String]) -> Option<()> {
        let (binding, init) = match split_top_level(declarator, "=") {
            Some(parts) => {
                let binding = parts.first()?.trim();
                let init = declarator[parts.first()?.len() + 1..].trim();
                // `==`, `===` or `=>` mean the binding was not split here.
                if init.starts_with(['=', '>']) {
                    return None;
                }
                (binding, Some(init))
            }
            None => (declarator, None),
        };
        // #21149: a plain binding, its annotation and its initializer each
        // sit on one line. A line break inside one may hide a second
        // statement (`let n: Array<string>` then a write on the next line),
        // so it is refused; a `{ .. }` pattern may still span lines.
        if (!binding.starts_with('{') && binding.contains('\n'))
            || init.is_some_and(|init| init.contains('\n'))
        {
            return None;
        }
        let is_param = |name: &str| params.iter().any(|param| param == name);
        if let Some(pattern) = binding.strip_prefix('{') {
            // `const { key, key: local } = param`, nothing nested or defaulted.
            let pattern = pattern.strip_suffix('}')?;
            let param = init.filter(|init| is_param(init))?;
            for entry in split_top_level(pattern, ",").unwrap_or_else(|| vec![pattern]) {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let (key, local) = entry.split_once(':').unwrap_or((entry, entry));
                let (key, local) = (key.trim(), local.trim());
                if !is_plain_identifier(key) {
                    return None;
                }
                self.bind(local, Some((param, key)), params)?;
            }
            return Some(());
        }
        // A type annotation (`const n: string = ..`) runs nothing.
        let name = binding
            .split_once(':')
            .map_or(binding, |(name, _)| name)
            .trim();
        let source = match init {
            None => None,
            Some(init) if parse_literal(init).is_some() || is_plain_identifier(init) => None,
            Some(init) => {
                let member = match split_top_level(init, "&&") {
                    // A literal object is truthy, so `param && param.key`
                    // reads the same property as `param.key`.
                    Some(parts) => match parts.as_slice() {
                        [base, member] if is_param(base.trim()) => {
                            Some(member.trim()).filter(|member| {
                                member
                                    .split_once('.')
                                    .is_some_and(|(receiver, _)| receiver.trim() == base.trim())
                            })
                        }
                        _ => None,
                    },
                    None => Some(init),
                }?;
                let (receiver, key) = member.split_once('.')?;
                let (receiver, key) = (receiver.trim(), key.trim());
                if !is_param(receiver) || !is_plain_identifier(key) {
                    return None;
                }
                Some((receiver, key))
            }
        };
        self.bind(name, source, params)
    }

    fn bind(&mut self, local: &str, source: Option<(&str, &str)>, params: &[String]) -> Option<()> {
        // A redeclared parameter or a repeated name is not read.
        if !is_plain_identifier(local)
            || params.iter().any(|param| param == local)
            || self.other.iter().any(|name| name == local)
            || self.derived.iter().any(|(name, _, _)| name == local)
        {
            return None;
        }
        match source {
            Some((param, key)) => {
                self.derived
                    .push((local.to_string(), param.to_string(), key.to_string()))
            }
            None => self.other.push(local.to_string()),
        }
        Some(())
    }
}

/// One owner call's argument bindings, read from literal arguments.
pub(crate) struct CallInputs<'a> {
    pub(crate) owner_source: &'a str,
    pub(crate) params: &'a [String],
    pub(crate) defaults: &'a [bool],
    /// Destructured options parameters (`{ a = 1 } = {}`), by position.
    pub(crate) options: &'a [OptionsParameter],
    pub(crate) arguments: &'a [String],
    /// The file the arguments are written in, whose extension decides whether
    /// `<` opens a type argument list, a JSX element or a comparison.
    pub(crate) test_file: &'a Path,
}

impl CallInputs<'_> {
    fn lookup(&self, name: &str) -> Option<Lit> {
        let Some(index) = self.params.iter().position(|param| param == name) else {
            return self.lookup_option(name);
        };
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        match self.arguments.get(index) {
            // An explicit `undefined` applies a parameter's default.
            Some(argument) => parse_literal(argument).filter(|literal| {
                *literal != Lit::Undef || !self.defaults.get(index).copied().unwrap_or(true)
            }),
            None if !self.defaults.get(index).copied().unwrap_or(true) => Some(Lit::Undef),
            None => None,
        }
    }

    /// The runtime shape of parameter `name` for this call, read from a
    /// literal argument; `None` for anything computed or rebound.
    fn shape(&self, name: &str) -> Option<Shape> {
        // A shadowed `Array` would make `Array.isArray` something else.
        if self.array_may_be_shadowed() {
            return None;
        }
        if let Some(literal) = self.lookup(name) {
            return Some(Shape::Prim(literal));
        }
        let index = self.params.iter().position(|param| param == name)?;
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        argument_shape(self.arguments.get(index)?)
    }

    /// Whether the global `Array` may not be the one `Array.isArray` names.
    fn array_may_be_shadowed(&self) -> bool {
        self.params.iter().any(|param| param == "Array")
            || owner_may_shadow_array(self.owner_source)
    }

    /// The statements before `condition`'s guard, read when the guard is the
    /// first-level `if` of a body whose parameters bind the call's arguments
    /// as written: no destructured options parameter and no default that could
    /// run, so nothing executes before the guard but those statements.
    fn entry_scope(&self, condition: &GuardCondition) -> Option<EntryScope> {
        let prefix = self.owner_source.get(condition.entry_prefix.clone()?)?;
        if !self.options.is_empty() {
            return None;
        }
        for (index, param) in self.params.iter().enumerate() {
            // A hoisted `function param() {}` replaces the argument.
            if owner_declares_function(self.owner_source, param) {
                return None;
            }
            if self.defaults.get(index).copied().unwrap_or(true)
                && !self.arguments.get(index).is_some_and(|argument| {
                    match parse_literal(argument) {
                        Some(literal) => literal != Lit::Undef,
                        None => argument_shape(argument).is_some(),
                    }
                })
            {
                return None;
            }
        }
        let mut scope = EntryScope::read(prefix, self.params)?;
        scope.counts_new_sets = condition.counts_new_sets;
        Some(scope)
    }

    /// The shape `text` (a parameter, a derived local or `param.key`) holds
    /// at an entry guard for this call.
    fn entry_value(&self, scope: &EntryScope, text: &str) -> Option<Shape> {
        let text = text.trim();
        let (param, key) = if is_plain_identifier(text) {
            match scope.derived.iter().find(|(local, _, _)| local == text) {
                Some((_, param, key)) => (param.as_str(), Some(key.as_str())),
                None => (text, None),
            }
        } else {
            let (receiver, key) = text.split_once('.')?;
            (receiver.trim(), Some(key.trim()))
        };
        let index = self.params.iter().position(|name| name == param)?;
        let argument = self.arguments.get(index);
        match key {
            Some(key) => own_property_shape(argument?, key),
            // `entry_scope` refused any default that could apply.
            None => match argument {
                None => Some(Shape::Prim(Lit::Undef)),
                Some(argument) => match parse_literal(argument) {
                    Some(literal) => Some(Shape::Prim(literal)),
                    None => argument_shape(argument),
                },
            },
        }
    }

    /// The value a destructured options property takes for this call.
    fn lookup_option(&self, name: &str) -> Option<Lit> {
        let (options, prop) = self
            .options
            .iter()
            .find_map(|options| Some((options, options.props.iter().find(|p| p.local == name)?)))?;
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        options.value_of(
            prop,
            self.arguments
                .get(options.index)
                .map(|argument| argument.as_str()),
        )
    }

    /// `Some(false)` when `condition` is provably false for this call and
    /// `Some(true)` when provably true; `None` when unreadable.
    fn evaluate(&self, condition: &GuardCondition) -> Option<bool> {
        // At a first-level guard the inputs are still the call's arguments,
        // whatever the body writes later, and member reads see the literal.
        if let Some(scope) = self.entry_scope(condition)
            && let Some(value) = self.evaluate_at(&condition.text, 0, Some(&scope))
        {
            return Some(value);
        }
        self.evaluate_at(&condition.text, 0, None)
    }

    fn evaluate_at(
        &self,
        condition: &str,
        depth: usize,
        entry: Option<&EntryScope>,
    ) -> Option<bool> {
        if depth > MAX_DEPTH {
            return None;
        }
        let condition = condition.trim();
        // A ternary (or optional chain) changes precedence. A `?` inside a
        // string literal (`s.includes("?")`) is neither (#22434).
        if ts_mask_literals_and_comments(condition).contains('?') {
            return None;
        }
        if let Some(parts) = split_top_level(condition, "||") {
            return or_of(
                parts
                    .iter()
                    .map(|part| self.evaluate_at(part, depth + 1, entry)),
            );
        }
        if let Some(parts) = split_top_level(condition, "&&") {
            return and_of(
                parts
                    .iter()
                    .map(|part| self.evaluate_at(part, depth + 1, entry)),
            );
        }
        if let Some(inner) = strip_outer_parens(condition) {
            return self.evaluate_at(inner, depth + 1, entry);
        }
        if let Some(rest) = condition.strip_prefix('!')
            && !rest.starts_with('=')
        {
            // `!x === y` negates `x` first, not the comparison.
            if has_top_level_comparison(rest) {
                return None;
            }
            return self.evaluate_at(rest, depth + 1, entry).map(|value| !value);
        }
        for operator in ["===", "!==", "==", "!=", "<=", ">=", "<", ">"] {
            if let Some((left, right)) = split_once_top_level(condition, operator) {
                // Carry the strict-only policy through operand grouping.
                let allow_typeof = !matches!(operator, "==" | "!=");
                if let Some(equal) = self.reference_equals(left, operator, right, entry) {
                    return Some(equal == matches!(operator, "===" | "=="));
                }
                let left = self.operand(left, 0, allow_typeof, entry)?;
                let right = self.operand(right, 0, allow_typeof, entry)?;
                return compare(&left, operator, &right);
            }
        }
        match self.operand(condition, 0, true, entry) {
            Some(value) => Some(value.truthy()),
            // An array, object or function literal argument is truthy.
            None => self.reference_shape(condition, entry).map(|_| true),
        }
    }

    /// The array, object or function literal argument `text` names, when it
    /// names one: a value that is never `null`, `undefined` or a primitive.
    fn reference_shape(&self, text: &str, entry: Option<&EntryScope>) -> Option<Shape> {
        let text = text.trim();
        let text = strip_outer_parens(text).map_or(text, str::trim);
        self.operand_shape(text, entry)
            .filter(|shape| !matches!(shape, Shape::Prim(_)))
    }

    /// #17978: whether `left <operator> right` compares an array, object or
    /// function literal argument with a primitive literal it can never equal:
    /// any primitive under `===` / `!==`, `null` or `undefined` under `==` /
    /// `!=` (other loose comparisons coerce). `Some(false)` is "not equal";
    /// `None` when the comparison is not of that form.
    fn reference_equals(
        &self,
        left: &str,
        operator: &str,
        right: &str,
        entry: Option<&EntryScope>,
    ) -> Option<bool> {
        let strict = matches!(operator, "===" | "!==");
        if !strict && !matches!(operator, "==" | "!=") {
            return None;
        }
        [(left, right), (right, left)]
            .into_iter()
            .find_map(|(literal, reference)| {
                let literal = parse_literal(literal)?;
                if !strict && !literal.nullish() {
                    return None;
                }
                self.reference_shape(reference, entry).map(|_| false)
            })
    }

    /// String indexing selects a UTF-16 code unit. An absent index can
    /// fall through to the prototype, and an isolated surrogate cannot be
    /// represented by a Rust string. Neither establishes a missed guard.
    fn string_index(&self, text: &str) -> Option<Lit> {
        let (name, index) = text.strip_suffix(']')?.split_once('[')?;
        let name = name.trim();
        let index = index.trim();
        if !is_plain_identifier(name)
            || !self.params.iter().any(|param| param == name)
            || !index.bytes().all(|byte| byte.is_ascii_digit())
            || (index.len() > 1 && index.starts_with('0'))
        {
            return None;
        }
        // A default can reassign an earlier parameter before the body
        // runs. Sloppy arguments aliasing, eval and escaped identifiers
        // can also bypass the ordinary direct-write check in lookup.
        if !self.options.is_empty()
            || self.defaults.iter().any(|default| *default)
            || self.owner_source.contains('\\')
            || ["arguments", "eval", "with"].iter().any(|word| {
                !super::mock_payload_guard::identifier_offsets(self.owner_source, word).is_empty()
            })
        {
            return None;
        }
        // A comma in a TypeScript type argument can split a single
        // expression into several apparent arguments. Require a simple
        // literal at every position before trusting the selected slot.
        if !self
            .arguments
            .iter()
            .all(|arg| parse_literal(arg).is_some())
        {
            return None;
        }
        let position = index.parse::<usize>().ok()?;
        let Lit::Str(value) = self.lookup(name)? else {
            return None;
        };
        // A template literal normalizes source line endings.
        if value.contains('\r') {
            return None;
        }
        let unit = value.encode_utf16().nth(position)?;
        Some(Lit::Str(char::from_u32(u32::from(unit))?.to_string()))
    }

    /// #21649: `param.size` for a `new Set(..)` argument of primitive
    /// literals (or none), at an entry guard. A `Set` counts each distinct
    /// value once. Reached only for a condition marked
    /// [`GuardCondition::counting_new_sets`], whose caller checked that the
    /// test file neither binds nor changes `Set`; other readers make no such check.
    fn set_size_of(&self, text: &str, entry: Option<&EntryScope>) -> Option<Lit> {
        entry.filter(|scope| scope.counts_new_sets)?;
        let receiver = text.strip_suffix(".size")?.trim();
        let index = self.params.iter().position(|param| param == receiver)?;
        let inner = self.arguments.get(index)?.trim().strip_prefix("new Set")?;
        let inner = after_simple_type_arguments(inner)?
            .strip_prefix('(')?
            .strip_suffix(')')?
            .trim();
        if inner.is_empty() {
            return Some(Lit::Num(0.0));
        }
        let elements = inner.strip_prefix('[')?.strip_suffix(']')?.trim();
        if !elements.is_empty() && !commas_separate_elements(elements) {
            return None;
        }
        // Keyed by the literal's debug text, which keeps `1` and `'1'` apart.
        let mut distinct = std::collections::HashSet::new();
        let parts = split_top_level(elements, ",").unwrap_or_else(|| vec![elements]);
        for (at, part) in parts.iter().enumerate() {
            // An empty list, or a trailing comma, adds no element.
            if part.trim().is_empty() && at + 1 == parts.len() {
                continue;
            }
            let literal = parse_literal(part)?;
            distinct.insert(match literal {
                // `-0 + 0` is `0`: a `Set` holds one zero.
                Lit::Num(number) => format!("{:?}", Lit::Num(number + 0.0)),
                other => format!("{other:?}"),
            });
        }
        Some(Lit::Num(distinct.len() as f64))
    }

    /// #17978: `param.length` for a text literal argument, or for an array
    /// literal argument at an entry guard (before the body can grow or
    /// shrink the array). Text of other than ASCII characters, an array with
    /// a spread or a hole, and a parameter the body rewrites are not read.
    fn length_of(&self, text: &str, entry: Option<&EntryScope>) -> Option<Lit> {
        let receiver = text.strip_suffix(".length")?.trim();
        if !is_plain_identifier(receiver) {
            return None;
        }
        if let Some(Lit::Str(value)) = self.lookup(receiver) {
            return value.is_ascii().then_some(Lit::Num(value.len() as f64));
        }
        entry?;
        let index = self.params.iter().position(|param| param == receiver)?;
        let argument = self.arguments.get(index)?.trim();
        if !matches!(self.entry_value(entry?, receiver), Some(Shape::Array)) {
            return None;
        }
        let inner = argument.strip_prefix('[')?.strip_suffix(']')?.trim();
        if inner.is_empty() {
            return Some(Lit::Num(0.0));
        }
        if !commas_separate_elements(inner) {
            return parsed_array_length(self.test_file, argument)
                .map(|length| Lit::Num(length as f64));
        }
        let elements = split_top_level(inner, ",").unwrap_or_else(|| vec![inner]);
        let plain = elements.iter().all(|element| {
            let element = element.trim();
            !element.is_empty() && !element.starts_with("...")
        });
        plain.then_some(Lit::Num(elements.len() as f64))
    }

    /// #20152: `name.startsWith("x")`, `.endsWith` or `.includes` where
    /// `name` holds a string literal for this call and the one argument is a
    /// string literal. These read the string and write nothing. A position
    /// argument, a non-literal needle, `?.` and a receiver that is not a
    /// bound string (a member, a call result, an array) are not read.
    fn string_test(&self, text: &str, entry: Option<&EntryScope>) -> Option<Lit> {
        let (receiver, call) = text.split_once('.')?;
        let receiver = receiver.trim();
        let (method, argument) = call.split_once('(')?;
        let test: fn(&str, &str) -> bool = match method.trim() {
            "startsWith" => |value, needle| value.starts_with(needle),
            "endsWith" => |value, needle| value.ends_with(needle),
            "includes" => |value, needle| value.contains(needle),
            _ => return None,
        };
        let Some(Lit::Str(needle)) = parse_literal(argument.strip_suffix(')')?) else {
            return None;
        };
        if !is_plain_identifier(receiver) {
            return None;
        }
        let value = match entry {
            Some(scope) => match self.entry_value(scope, receiver)? {
                Shape::Prim(literal) => literal,
                Shape::Array | Shape::Object | Shape::Function => return None,
            },
            None => self.lookup(receiver)?,
        };
        match value {
            Lit::Str(value) => Some(Lit::Bool(test(&value, &needle))),
            _ => None,
        }
    }

    /// The shape of a guard operand: at entry a parameter, derived local or
    /// `param.key`; elsewhere a stable plain parameter only.
    fn operand_shape(&self, text: &str, entry: Option<&EntryScope>) -> Option<Shape> {
        match entry {
            Some(scope) => self.entry_value(scope, text),
            None => is_plain_identifier(text)
                .then(|| self.shape(text))
                .flatten(),
        }
    }

    fn operand(
        &self,
        text: &str,
        depth: usize,
        allow_typeof: bool,
        entry: Option<&EntryScope>,
    ) -> Option<Lit> {
        if depth > MAX_DEPTH {
            return None;
        }
        let text = text.trim();
        if let Some(inner) = strip_outer_parens(text) {
            return self.operand(inner, depth + 1, allow_typeof, entry);
        }
        if let Some(literal) = parse_literal(text) {
            return Some(literal);
        }
        if let Some(name) = text
            .strip_prefix("Array.isArray(")
            .and_then(|rest| rest.strip_suffix(')'))
            .map(str::trim)
        {
            // A shadowed `Array` would make `Array.isArray` something else.
            if self.array_may_be_shadowed() {
                return None;
            }
            return match self.operand_shape(name, entry)? {
                Shape::Array => Some(Lit::Bool(true)),
                _ => Some(Lit::Bool(false)),
            };
        }
        if is_typeof_expression(text) {
            if !allow_typeof {
                return None;
            }
            let name = text["typeof".len()..].trim();
            let kind = self.operand_shape(name, entry)?.typeof_name();
            return Some(Lit::Str(kind.to_string()));
        }
        if let Some(size) = self.set_size_of(text, entry) {
            return Some(size);
        }
        if let Some(value) = self
            .length_of(text, entry)
            .or_else(|| self.string_index(text))
        {
            return Some(value);
        }
        if let Some(found) = self.string_test(text, entry) {
            return Some(found);
        }
        if let Some(scope) = entry {
            return match self.entry_value(scope, text)? {
                Shape::Prim(literal) => Some(literal),
                Shape::Array | Shape::Object | Shape::Function => None,
            };
        }
        if is_plain_identifier(text) {
            return self.lookup(text);
        }
        None
    }
}

/// `text` past a leading `<..>` of plain type names (`<number>`,
/// `<string | Item[]>`), or `text` itself when it opens none.
fn after_simple_type_arguments(text: &str) -> Option<&str> {
    if !text.starts_with('<') {
        return Some(text);
    }
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return text.get(at + 1..);
                }
            }
            _ if is_identifier_char(c) || " |.,[]".contains(c) => {}
            _ => return None,
        }
    }
    None
}

/// #18637: whether `split_top_level` can be trusted with the commas in an
/// array literal's body. The splitter tracks quotes and
/// `()[]{}` only, so a comma in a generic argument list (`new Map<K, V>()`),
/// a regex literal (`/,/`), a comment, a nested template or after an escaped
/// quote would be counted as an element boundary. Text holding `<` or `/`
/// outside a string, a backslash, an interpolation or an open quote is left
/// to `parsed_array_length`.
fn commas_separate_elements(inner: &str) -> bool {
    if inner.contains('\\') || inner.contains("${") {
        return false;
    }
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                '<' | '/' => return false,
                _ => {}
            },
        }
    }
    quote.is_none()
}

/// #18637: the element count the parser gives an array literal written in
/// `file`, or `None` for a spread, a hole, or text that is not one whole array
/// literal.
fn parsed_array_length(file: &Path, argument: &str) -> Option<usize> {
    parse_on_worker(file, argument, |file, source, allocator| {
        // An `await` element is an expression only in a module's grammar.
        let source_type = source_type_for(file).with_module(true);
        let expression = Parser::new(allocator, source, source_type)
            .parse_expression()
            .ok()?;
        let Expression::ArrayExpression(array) = expression else {
            return None;
        };
        let plain = array.span.source_text(source) == source
            && array.elements.iter().all(|element| {
                !matches!(
                    element,
                    ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_)
                )
            });
        plain.then_some(array.elements.len())
    })
    .ok()
    .flatten()
}

/// Whether `inputs` provably keep one arm closed: some needed condition is
/// provably the opposite of what the arm needs.
pub(crate) fn call_excludes_arm(inputs: &CallInputs<'_>, conditions: &[GuardCondition]) -> bool {
    // A spread argument shifts every later position.
    if inputs
        .arguments
        .iter()
        .any(|argument| argument.trim_start().starts_with("..."))
    {
        return false;
    }
    // The evaluator reads these words as literals before it looks up a
    // binding, so a parameter that takes one of them as its name is unread.
    let literal_word = |name: &str| matches!(name, "undefined" | "NaN" | "Infinity");
    if inputs.params.iter().any(|param| literal_word(param))
        || inputs
            .options
            .iter()
            .flat_map(|options| options.props.iter())
            .any(|prop| literal_word(&prop.local))
    {
        return false;
    }
    conditions
        .iter()
        .any(|condition| inputs.evaluate(condition) == Some(!condition.want))
}

/// Whether `inputs` provably enter the arm: every needed condition is
/// provably what the arm needs. The proof is [`call_excludes_arm`] failing the
/// opposite of each condition, so an unreadable one proves nothing (#20478).
pub(crate) fn call_enters_arm(inputs: &CallInputs<'_>, conditions: &[GuardCondition]) -> bool {
    !conditions.is_empty()
        && conditions.iter().all(|condition| {
            let mut opposite = condition.clone();
            opposite.want = !condition.want;
            call_excludes_arm(inputs, std::slice::from_ref(&opposite))
        })
}

/// #18186: the conditions under which each `return` / `throw` before the
/// changed line leaves the owner, one condition list per exit (all must hold
/// for the exit to be taken). `Some(vec![])` means no exit precedes the line;
/// `None` means the line is not exactly located or an exit has a shape this
/// reader cannot bound (a loop or unguarded exit, a multi-line head, several
/// exits on one line), which the caller treats as "may exit".
pub(crate) fn early_exits_before(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
) -> Option<Vec<Vec<GuardCondition>>> {
    let wanted = line_text.trim();
    if wanted.is_empty() {
        return None;
    }
    // CRLF line ends are read as LF; a lone `\r` elsewhere stays refused.
    let normalized = owner_source.replace("\r\n", "\n");
    let owner_source = normalized.as_str();
    let lines: Vec<&str> = owner_source.lines().collect();
    let index = changed_line
        .checked_sub(start_line)
        .filter(|at| lines.get(*at).is_some_and(|line| line.trim() == wanted))?;
    let masked = super::classifier::ts_mask_keeping_byte_offsets(owner_source);
    let masked_lines: Vec<&str> = masked.lines().collect();
    if masked_lines.len() != lines.len() {
        return None;
    }
    let mut exits = Vec::new();
    // The header line (index 0) holds the signature, not a statement.
    for at in 1..index {
        let masked_line = masked_lines[at];
        // A `break` / `continue` (possibly labeled) can leave a block or
        // loop that holds the changed line, and an `assert(` / `invariant(`
        // / `expect(` statement throws: neither is bounded by a guard here.
        if ["break", "continue"]
            .iter()
            .any(|word| !word_offsets(masked_line, word).is_empty())
            || implicit_throw_call(masked_line)
        {
            return None;
        }
        let count = ["return", "throw"]
            .iter()
            .map(|word| word_offsets(masked_line, word).len())
            .sum::<usize>()
            + exit_call_count(masked_line);
        if count == 0 {
            continue;
        }
        // The readers below index bytes, so a lone CR or a non-ASCII literal
        // or comment on the line is refused.
        if count > 1 || owner_source.contains('\r') || masked_line.len() != lines[at].len() {
            return None;
        }
        if let Some(condition) = inline_if_exit(masked_line, lines[at]) {
            exits.push(vec![GuardCondition::inline(condition)]);
            continue;
        }
        exits.push(enclosing_conditions(
            owner_source,
            start_line,
            start_line + at,
            lines[at],
        )?);
    }
    Some(exits)
}

/// `x.exit(` / `x.abort(` calls (`process.exit`, `Deno.exit`, ...): they end
/// the run like a `return`.
pub(super) fn exit_call_count(masked_line: &str) -> usize {
    ["exit", "abort"]
        .iter()
        .map(|word| {
            word_offsets(masked_line, word)
                .into_iter()
                .filter(|at| {
                    masked_line[..*at].ends_with('.')
                        && masked_line[at + word.len()..].trim_start().starts_with('(')
                })
                .count()
        })
        .sum()
}

/// A statement call to `assert` / `invariant` / `expect` (also `assert.ok(`):
/// it throws on a failed check, so the line after it may never run.
pub(super) fn implicit_throw_call(masked_line: &str) -> bool {
    ["assert", "invariant", "expect"].iter().any(|word| {
        word_offsets(masked_line, word).into_iter().any(|at| {
            let rest = masked_line[at + word.len()..].trim_start();
            rest.starts_with('(') || rest.starts_with('.')
        })
    })
}

fn starts_with_exit_call(body: &str) -> bool {
    let end = body
        .find(|c: char| !(is_identifier_char(c) || c == '.'))
        .unwrap_or(body.len());
    let callee = &body[..end];
    (callee.ends_with(".exit") || callee.ends_with(".abort"))
        && body[end..].trim_start().starts_with('(')
}

fn word_offsets(text: &str, word: &str) -> Vec<usize> {
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(|at| {
            !text[..*at].ends_with(is_identifier_char)
                && !text[at + word.len()..].starts_with(is_identifier_char)
        })
        .collect()
}

/// `if (cond) return ...;` or `if (cond) { return ...; }` on one line: the
/// condition text. Anything else on the line (an `else`, a second statement
/// after the exit, an unclosed head) is `None`.
fn inline_if_exit(masked_line: &str, original_line: &str) -> Option<String> {
    let lead = masked_line.len() - masked_line.trim_start().len();
    let rest = masked_line[lead..].strip_prefix("if")?;
    let rest_offset = lead + 2;
    let open = rest.find('(')?;
    if !rest[..open].trim().is_empty() {
        return None;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in rest.char_indices().skip(open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let tail = rest[close + 1..].trim();
    let body = match tail.strip_prefix('{') {
        Some(inner) => inner.trim_end().strip_suffix('}')?.trim(),
        None => tail,
    };
    // One exit statement and nothing else on the line.
    if !(starts_with_word(body, "return")
        || starts_with_word(body, "throw")
        || starts_with_exit_call(body))
        || body.contains('{')
        || body.contains('}')
        || body.trim_end_matches(';').contains(';')
        || contains_word(body, "else")
    {
        return None;
    }
    let from = rest_offset + open + 1;
    let to = rest_offset + close;
    Some(original_line.get(from..to)?.trim().to_owned())
}

/// Whether some early exit may be taken by this call: unless every exit's
/// guard is provably unmet for the literal arguments, the changed line may
/// never run for the call.
pub(crate) fn call_may_exit_early(inputs: &CallInputs<'_>, exits: &[Vec<GuardCondition>]) -> bool {
    exits
        .iter()
        .any(|conditions| !call_excludes_arm(inputs, conditions))
}

fn has_top_level_comparison(text: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' | '<' | '>' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// How many word-bounded `name` references the masked test text holds.
/// The call reader parses the raw text, so a call it cannot read (a comment
/// between the name and `(`) or one it reads inside a literal makes the two
/// counts differ, and the guard then keeps the ladder verdict (#16435 review).
pub(crate) fn owner_reference_count(masked: &str, name: &str) -> usize {
    if name.is_empty() {
        return 0;
    }
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            !masked[..*at]
                .chars()
                .next_back()
                .is_some_and(is_identifier_char)
                && !masked[at + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_identifier_char)
        })
        .count()
}

/// #17978: `masked` with each object-literal key spelled `name` blanked, so
/// `name({ name: "bo" })` holds one reference to an owner called `name`.
/// A key is the word directly after `{` or `,` and directly before `:`,
/// inside braces that open in value position (after `(`, `,`, `[`, `=`, `:`
/// or `return`). A shorthand `{ name }`, a ternary arm, a typed callback
/// parameter and a block label are left as they are.
pub(crate) fn blank_object_keys(masked: &str, name: &str) -> String {
    if name.is_empty() {
        return masked.to_string();
    }
    let mut blanked = masked.as_bytes().to_vec();
    for (at, _) in masked.match_indices(name) {
        let before = masked[..at].trim_end();
        let after = &masked[at + name.len()..];
        let word = !masked[..at]
            .chars()
            .next_back()
            .is_some_and(is_identifier_char)
            && !after.chars().next().is_some_and(is_identifier_char);
        if word
            && after.trim_start().starts_with(':')
            && before.ends_with(['{', ','])
            && opens_object_value(&masked[..at])
        {
            blanked[at..at + name.len()].fill(b' ');
        }
    }
    String::from_utf8(blanked).unwrap_or_else(|_| masked.to_string())
}

/// #17978: `masked` with each `param.name` read blanked, for a parameter in
/// `params`: `item.price` inside `price(item)` reads the argument's property
/// and does not name the owner. A call through the member (`item.price()`),
/// a longer chain (`a.item.price`) and optional chaining are left as they
/// are.
pub(crate) fn blank_parameter_members(masked: &str, name: &str, params: &[&str]) -> String {
    if name.is_empty() {
        return masked.to_string();
    }
    let mut blanked = masked.as_bytes().to_vec();
    for (at, _) in masked.match_indices(name) {
        let after = &masked[at + name.len()..];
        if after.chars().next().is_some_and(is_identifier_char)
            || after.trim_start().starts_with('(')
        {
            continue;
        }
        let Some(receiver_end) = masked[..at].strip_suffix('.') else {
            continue;
        };
        let start = receiver_end.trim_end_matches(is_identifier_char).len();
        let receiver = &receiver_end[start..];
        let chained = masked[..start].trim_end().ends_with('.');
        if !chained && params.contains(&receiver) {
            blanked[at..at + name.len()].fill(b' ');
        }
    }
    String::from_utf8(blanked).unwrap_or_else(|_| masked.to_string())
}

/// Whether the innermost bracket still open at the end of `prefix` is a `{`
/// written where a value is expected.
fn opens_object_value(prefix: &str) -> bool {
    let mut depth = 0usize;
    for (at, c) in prefix.char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '{' => {
                let before = prefix[..at].trim_end();
                return before.ends_with(['(', ',', '[', ':'])
                    || (before.ends_with('=') && !before.ends_with("=="))
                    || before
                        .strip_suffix("return")
                        .is_some_and(|rest| !rest.ends_with(is_identifier_char));
            }
            '(' | '[' => return false,
            _ => {}
        }
    }
    false
}

/// The registration text with its leading registration root spelled `test`
/// (#16435). Extraction already proved that root is a known runner
/// registration, so a renamed root (`import { test as t } from 'vitest'`) is
/// read like the `test` it binds. Only the outer callee is rewritten: a
/// nested call through the alias is still an unknown call.
pub(crate) fn registration_root_as_test(registration: &str) -> String {
    let end = registration
        .find(|c: char| !is_identifier_char(c))
        .unwrap_or(registration.len());
    if end == 0 {
        return registration.to_string();
    }
    format!("test{}", &registration[end..])
}

/// Whether every call-shaped identifier in the (masked) test text is one of
/// `allowed`, and every member call hangs off an owner namespace receiver,
/// a test-framework object, or an already-checked call result. Any other
/// call could be a file-local helper that reaches the owner with an input
/// the test text does not show.
pub(crate) fn calls_only_allowed(test_text: &str, allowed: &[&str], receivers: &[String]) -> bool {
    let masked = ts_mask_literals_and_comments(test_text);
    let chars: Vec<char> = masked.chars().collect();
    // `ns['owner'](..)` / `ns[key](..)`: a bracket-indexed call hides its
    // callee from the identifier scan below.
    for (at, c) in chars.iter().enumerate() {
        if *c == ']' && chars[at + 1..].iter().find(|c| !c.is_whitespace()) == Some(&'(') {
            return false;
        }
    }
    let mut at = 0usize;
    while at < chars.len() {
        if is_identifier_char(chars[at]) && (at == 0 || !is_identifier_char(chars[at - 1])) {
            let mut end = at;
            while end < chars.len() && is_identifier_char(chars[end]) {
                end += 1;
            }
            let word: String = chars[at..end].iter().collect();
            let mut next = end;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            let calls = chars.get(next) == Some(&'(');
            let before = chars[..at].iter().rev().find(|c| !c.is_whitespace());
            let is_member = before == Some(&'.');
            if calls && is_member && !member_receiver_is_readable(&chars, at, receivers) {
                return false;
            }
            let keyword = matches!(
                word.as_str(),
                "if" | "for"
                    | "while"
                    | "switch"
                    | "catch"
                    | "function"
                    | "return"
                    | "await"
                    | "async"
                    | "typeof"
                    | "void"
                    | "new"
                    | "of"
                    | "in"
            );
            if calls && !is_member && !keyword && !allowed.contains(&word.as_str()) {
                return false;
            }
            at = end;
        } else {
            at += 1;
        }
    }
    true
}

/// Deepest nesting the condition reader follows before it gives up.
const MAX_DEPTH: usize = 32;

/// Harmless `jest` / `vi` members: they build or configure mocks and timers
/// but never load a module or run its code (`requireActual`, `requireMock`
/// and `createMockFromModule` do).
const HARMLESS_MOCK_MEMBERS: [&str; 16] = [
    "fn",
    "spyOn",
    "mock",
    "unmock",
    "doMock",
    "useFakeTimers",
    "useRealTimers",
    "setSystemTime",
    "advanceTimersByTime",
    "runAllTimers",
    "clearAllMocks",
    "resetAllMocks",
    "restoreAllMocks",
    "clearAllTimers",
    "isMockFunction",
    "mocked",
];

/// Longest backward scan over a call's arguments before the reader gives up.
const MAX_RECEIVER_SCAN: usize = 4000;

/// Whether the member call whose name starts at `at` hangs off a receiver the
/// reader can account for: an owner namespace (no call hop), a test-runner
/// object, `expect(..)` / `assert(..)` and their chains, or a harmless
/// `jest` / `vi` member. A chain off any other call result, an index or a
/// parenthesized expression is unreadable.
fn member_receiver_is_readable(chars: &[char], at: usize, receivers: &[String]) -> bool {
    let mut end = at;
    let mut via_call = false;
    // Member names from the call back toward the root (`jest.fn().x` has
    // `x`, then `fn`).
    let mut members: Vec<String> = Vec::new();
    {
        let mut k = at;
        while k < chars.len() && is_identifier_char(chars[k]) {
            k += 1;
        }
        members.push(chars[at..k].iter().collect());
    }
    loop {
        // `end` is just after a `.`; step to the receiver's last token.
        let mut i = end;
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 || chars[i - 1] != '.' {
            return false;
        }
        i -= 1;
        // Optional chaining `?.`.
        if i > 0 && chars[i - 1] == '?' {
            i -= 1;
        }
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return false;
        }
        if chars[i - 1] == ']' {
            return false;
        }
        if chars[i - 1] == ')' {
            via_call = true;
            // Step to the call's callee: `expect(x).toBe(` roots at `expect`.
            let mut depth = 0usize;
            let mut open = None;
            for (scanned, k) in (0..i).rev().enumerate() {
                if scanned > MAX_RECEIVER_SCAN {
                    return false;
                }
                match chars[k] {
                    ')' => depth += 1,
                    '(' => {
                        depth -= 1;
                        if depth == 0 {
                            open = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(open) = open else {
                return false;
            };
            let mut k = open;
            while k > 0 && chars[k - 1].is_whitespace() {
                k -= 1;
            }
            i = k;
        }
        let stop = i;
        while i > 0 && is_identifier_char(chars[i - 1]) {
            i -= 1;
        }
        if i == stop {
            return false;
        }
        let word: String = chars[i..stop].iter().collect();
        let mut j = i;
        while j > 0 && chars[j - 1].is_whitespace() {
            j -= 1;
        }
        if j > 0 && chars[j - 1] == '.' {
            members.push(word);
            end = i;
            continue;
        }
        return match word.as_str() {
            "expect" | "assert" => true,
            "test" | "it" | "describe" => !via_call,
            "jest" | "vi" => members
                .last()
                .is_some_and(|member| HARMLESS_MOCK_MEMBERS.contains(&member.as_str())),
            _ => !via_call && receivers.contains(&word),
        };
    }
}

fn or_of(values: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut all_false = true;
    for value in values {
        match value {
            Some(true) => return Some(true),
            Some(false) => {}
            None => all_false = false,
        }
    }
    all_false.then_some(false)
}

fn and_of(values: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut all_true = true;
    for value in values {
        match value {
            Some(false) => return Some(false),
            Some(true) => {}
            None => all_true = false,
        }
    }
    all_true.then_some(true)
}

/// What a literal argument is at runtime, beyond the primitives.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Prim(Lit),
    Array,
    Object,
    Function,
}

impl Shape {
    fn typeof_name(&self) -> &'static str {
        match self {
            Shape::Prim(Lit::Num(_)) => "number",
            Shape::Prim(Lit::Str(_)) => "string",
            Shape::Prim(Lit::Bool(_)) => "boolean",
            Shape::Prim(Lit::Undef) => "undefined",
            Shape::Prim(Lit::Null) | Shape::Array | Shape::Object => "object",
            Shape::Function => "function",
        }
    }
}

/// Whether the owner declares `function name`, which a body hoists over the
/// parameter of that name before its first statement runs.
fn owner_declares_function(owner_source: &str, name: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    super::mock_payload_guard::identifier_offsets(&masked, "function")
        .into_iter()
        .any(|at| {
            let rest = masked[at + "function".len()..].trim_start();
            let rest = rest.strip_prefix('*').map_or(rest, str::trim_start);
            rest.strip_prefix(name)
                .is_some_and(|after| !after.starts_with(is_identifier_char))
        })
}

/// Whether the owner mentions `Array` other than as a read `Array.member`
/// or a type `Array<..>`: a local binding (`const Array`, `{ Array }`) may
/// shadow the global, and a member write or delete (`Array.isArray = ..`,
/// `delete Array.isArray`) may replace the predicate. A module-level
/// import or patch is not visible here.
fn owner_may_shadow_array(owner_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    super::mock_payload_guard::identifier_offsets(&masked, "Array")
        .into_iter()
        .any(|at| {
            let rest = masked[at + "Array".len()..].trim_start();
            if rest.starts_with('<') {
                return false;
            }
            let Some(member) = rest.strip_prefix('.') else {
                return true;
            };
            let after = member
                .trim_start()
                .trim_start_matches(is_identifier_char)
                .trim_start();
            let writes =
                after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
            let compound = ["+=", "-=", "||=", "&&=", "??="]
                .iter()
                .any(|op| after.starts_with(op));
            writes || compound || masked[..at].trim_end().ends_with("delete")
        })
}

fn is_plain_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(is_identifier_char)
        && !text.starts_with(|c: char| c.is_ascii_digit())
}

fn is_typeof_expression(text: &str) -> bool {
    text.trim()
        .strip_prefix("typeof")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// Whether `text[0]` opens a bracket that closes exactly at the last char.
fn wraps_whole(masked: &str, open: char, close: char) -> bool {
    let mut depth = 0usize;
    let last = masked.len().saturating_sub(1);
    for (at, c) in masked.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = match depth.checked_sub(1) {
                Some(depth) => depth,
                None => return false,
            };
            if depth == 0 {
                return at == last;
            }
        } else if at == 0 {
            return false;
        }
    }
    false
}

/// An array, object or arrow-function literal argument; `None` otherwise.
fn argument_shape(argument: &str) -> Option<Shape> {
    let text = argument.trim();
    let masked = super::classifier::ts_mask_keeping_byte_offsets(text);
    if masked.len() != text.len() {
        return None;
    }
    if text.starts_with('[') && wraps_whole(&masked, '[', ']') {
        return Some(Shape::Array);
    }
    if text.starts_with('{') && wraps_whole(&masked, '{', '}') {
        return Some(Shape::Object);
    }
    // An arrow's parameter list is a lone identifier or one whole group.
    let (head, _) = masked.split_once("=>")?;
    let head = head.trim();
    let head = head
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('('))
        .map_or(head, str::trim_start);
    let params_only =
        is_plain_identifier(head) || (head.starts_with('(') && wraps_whole(head, '(', ')'));
    params_only.then_some(Shape::Function)
}

fn compare(left: &Lit, operator: &str, right: &Lit) -> Option<bool> {
    match operator {
        "===" | "!==" => {
            let equal = left.same_kind(right) && left == right;
            Some(equal == (operator == "==="))
        }
        "==" | "!=" => {
            let equal = if left.same_kind(right) {
                left == right
            } else if left.nullish() && right.nullish() {
                true
            } else if left.nullish() || right.nullish() {
                false
            } else {
                // Loose coercion between number, string and boolean.
                return None;
            };
            Some(equal == (operator == "=="))
        }
        _ => match (left, right) {
            (Lit::Num(a), Lit::Num(b)) => Some(match operator {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                _ => a >= b,
            }),
            _ => None,
        },
    }
}

/// A literal the way a test writes it, or `None` for anything computed.
fn parse_literal(text: &str) -> Option<Lit> {
    let text = text.trim();
    match text {
        "true" => return Some(Lit::Bool(true)),
        "false" => return Some(Lit::Bool(false)),
        "null" => return Some(Lit::Null),
        "undefined" => return Some(Lit::Undef),
        _ => {}
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 {
        let (first, last) = (bytes[0], bytes[bytes.len() - 1]);
        if first == last && matches!(first, b'\'' | b'"' | b'`') {
            let inner = &text[1..text.len() - 1];
            let interpolates = first == b'`' && inner.contains("${");
            // #18637: JS reads a raw CRLF in a template literal as one
            // character, so the text's length here would be one too high.
            let carriage_return = inner.contains('\r');
            let plain = !(inner.contains('\\')
                || inner.contains(first as char)
                || interpolates
                || carriage_return);
            return plain.then(|| Lit::Str(inner.to_string()));
        }
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    // Legacy octal (`010`) is not decimal.
    if digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") {
        return None;
    }
    let well_formed = !digits.is_empty()
        && digits.chars().next().is_some_and(|c| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1
        && !digits.ends_with('.');
    if well_formed {
        return text.parse::<f64>().ok().map(Lit::Num);
    }
    None
}

fn strip_outer_parens(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0usize;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// Split at every top-level `operator`, or `None` when it does not occur.
fn split_top_level<'a>(text: &'a str, operator: &str) -> Option<Vec<&'a str>> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut quote: Option<char> = None;
    let mut at = 0usize;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next()?;
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
        } else if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
        } else if matches!(c, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(c, ')' | ']' | '}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && rest.starts_with(operator) {
            parts.push(&text[start..at]);
            start = at + operator.len();
            at = start;
            continue;
        }
        at += c.len_utf8();
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(&text[start..]);
    Some(parts)
}

/// Split at the single top-level comparison `operator`, refusing text that
/// holds a longer operator containing it or a second comparison.
fn split_once_top_level<'a>(text: &'a str, operator: &str) -> Option<(&'a str, &'a str)> {
    let mut found = None;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (at, c) in text.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && text[at..].starts_with(operator) => {
                let before = text[..at].chars().next_back();
                let after = text[at + operator.len()..].chars().next();
                // `==` inside `===`, `<` inside `<=`, and so on.
                if matches!(before, Some('=' | '!' | '<' | '>'))
                    || matches!(after, Some('='))
                    || (operator.len() == 1 && matches!(after, Some('<' | '>')))
                {
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                found = Some(at);
            }
            _ => {}
        }
    }
    let at = found?;
    Some((&text[..at], &text[at + operator.len()..]))
}

#[cfg(test)]
mod tests;
