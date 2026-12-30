//! #17759: a change that collapses a conditional `c ? a : b` to one of its
//! arms needs a tested input that selects the removed arm.
//!
//! `return proto ? proto + input : input;` becoming `return input;` differs
//! only where `proto` is truthy. An exact assertion on `parse("b")` passes on
//! both versions, however exact the matcher is, because no tested call enters
//! the removed arm. So an `exposed` ladder result whose change is one
//! collapsed conditional keeps its credit only when an observed owner call's
//! literal arguments make the old and the new expression evaluate to
//! different values; otherwise it reads `weakly_exposed`. Only credit is
//! withdrawn here, never added.

use super::*;

/// A conditional expression one side of the change carries and the other
/// replaces with one of its arms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollapsedTernary {
    /// The condition as written.
    pub(crate) condition: String,
    /// `true` when the new line keeps the consequent (the removed arm is the
    /// alternate, reached when the condition is falsy).
    pub(crate) kept_consequent: bool,
    /// The removed arm as written.
    pub(crate) removed_arm: String,
    /// The kept arm as written.
    pub(crate) kept_arm: String,
}

impl CollapsedTernary {
    /// The missing-evidence line for the owner. It speaks only about the
    /// changed line: the dropped arm may live on in a callee, a sibling method
    /// or another file, and an unchanged guard or default may already handle
    /// the input that selected it (#20257).
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let (when, kept) = if self.kept_consequent {
            ("falsy", "true")
        } else {
            ("truthy", "false")
        };
        format!(
            "On its changed line, `{owner}` collapses the conditional `{} ? .. : ..` to its {kept}-branch arm and drops `{}`. No related test is shown to pass an input on which `{}` is {when} and the two arms give different results. If such an input exists and no test passes it, add that case and assert its exact result, unless something else (an earlier guard, a default, the surrounding expression, or another change in this diff) makes the old and the new code return the same value for it. ripr credits such a case only when the conditional was the whole returned expression, it reads the return as running on every call, and it can evaluate the condition and both arms on literal arguments, so this line can stay listed after the case is there.",
            self.condition, self.removed_arm, self.condition
        )
    }

    /// #20257: the missing-evidence line when the diff changes other lines of
    /// the owner's file and the owner's own change is not shown to be this
    /// one line. A line pair alone cannot show that the arm is gone:
    /// `return m ? m[1] : undefined;` becoming `if (!m || ..) { return
    /// undefined; } return m[1];` keeps both arms. The credit stays withheld,
    /// because no tested call is shown to tell the versions apart, but the
    /// line does not claim an arm was removed or name an input.
    pub(crate) fn limitation_among_other_changes(&self, owner: &str) -> String {
        format!(
            "This line of `{owner}` used to hold the conditional `{} ? .. : ..` and now holds one of its arms. The diff also changes other lines in this file, so ripr cannot tell whether an arm was removed or moved. No related test is shown to pass an input on which the old and the new code return different values. If no test yet asserts the exact result for an input the change affects, add one. ripr credits such a case only on a returned expression that it reads as running on every call and that it can evaluate, old and new, on literal arguments, so this line can stay listed after the case is there.",
            self.condition
        )
    }
}

/// `text` without the whitespace outside its literals, so a reformatted line
/// compares equal while `"a b"` and `"ab"` stay different. Whitespace is kept
/// inside a quoted string, inside template text (a stack follows nested
/// templates and `${...}` interpolations) and inside a regex literal (a `/`
/// whose span up to the next `/` is masked). When the mask does not align
/// with the text, nothing is removed, so the comparisons below find no
/// collapse and the previous result stays.
pub(crate) fn ts_squash_code_whitespace(text: &str) -> String {
    let original: Vec<char> = text.chars().collect();
    let masked: Vec<char> = ts_mask_literals_and_comments(text).chars().collect();
    if masked.len() != original.len() {
        return text.to_string();
    }
    // A backtick on the stack marks template text, `$` an interpolation and
    // `{` a code brace.
    let mut stack: Vec<char> = Vec::new();
    let mut quote: Option<char> = None;
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < original.len() {
        let (c, m) = (original[index], masked[index]);
        let next = masked.get(index + 1).copied();
        index += 1;
        if let Some(open) = quote {
            if m == open {
                quote = None;
            }
            out.push(c);
            continue;
        }
        if stack.last() == Some(&'`') {
            if m == '`' {
                stack.pop();
            } else if m == '$' && next == Some('{') {
                stack.push('$');
                out.push(c);
                out.push(original[index]);
                index += 1;
                continue;
            }
            out.push(c);
            continue;
        }
        match m {
            '"' | '\'' => quote = Some(m),
            '`' => stack.push('`'),
            '{' => stack.push('{'),
            '}' => {
                stack.pop();
            }
            '/' => {
                if let Some(close) = masked[index..].iter().position(|&at| at == '/') {
                    let body = index..index + close;
                    if close > 0
                        && masked[body.clone()].iter().all(|at| at.is_whitespace())
                        && original[body.clone()].iter().any(|at| !at.is_whitespace())
                    {
                        out.push(c);
                        out.extend(&original[body.start..=body.end]);
                        index = body.end + 1;
                        continue;
                    }
                }
            }
            _ if c.is_whitespace() => continue,
            _ => {}
        }
        out.push(c);
    }
    out
}

fn squash(text: &str) -> String {
    ts_squash_code_whitespace(text)
}

/// The collapsed conditional between `old_line` and `new_line`: the old line
/// holds `L cond ? A : B R` and the new line holds `L A R` or `L B R`. The
/// condition must be one operand at a position where a conditional starts, and
/// must name something (`true ? a : b` is the same for every input). Arms that
/// read the same are no change. Anything else is `None`.
pub(crate) fn ts_collapsed_ternary(old_line: &str, new_line: &str) -> Option<CollapsedTernary> {
    let old: Vec<char> = old_line.trim().chars().collect();
    let new_squashed = squash(new_line);
    let masked: Vec<char> = ts_mask_literals_and_comments(old_line.trim())
        .chars()
        .collect();
    if masked.len() != old.len() || squash(old_line) == new_squashed {
        return None;
    }
    let text = |from: usize, to: usize| -> String { old[from..to].iter().collect() };
    // The first `?` of a conditional, at any bracket depth: the conditional
    // may be an argument (`f(a ? b : c, d)`), which the arm scan below bounds.
    let question = (1..masked.len()).find(|&index| opens_ternary(&masked, index))?;
    // The matching `:` (nested conditionals in the consequent open more `?`)
    // and the end of the alternate: a delimiter that closes the expression.
    let (mut colon, mut end, mut open, mut depth) = (None, masked.len(), 0usize, 0usize);
    for (index, &c) in masked.iter().enumerate().skip(question + 1) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    end = index;
                    break;
                }
                depth -= 1;
            }
            '?' if depth == 0 && opens_ternary(&masked, index) => open += 1,
            ':' if depth == 0 && colon.is_none() => {
                if open == 0 {
                    colon = Some(index);
                } else {
                    open -= 1;
                }
            }
            ',' | ';' if depth == 0 && colon.is_some() => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let consequent = text(question + 1, colon);
    let alternate = text(colon + 1, end);
    if squash(&consequent) == squash(&alternate)
        || consequent.trim().is_empty()
        || alternate.trim().is_empty()
    {
        return None;
    }
    (0..=question).find_map(|start| {
        let condition = text(start, question);
        if !is_condition(&condition) || !names_something(&condition) {
            return None;
        }
        let before = text(0, start);
        if !opens_conditional(&before) {
            return None;
        }
        let after = text(end, old.len());
        let kept_alternate = squash(&format!("{before}{alternate}{after}")) == new_squashed;
        let kept_consequent = squash(&format!("{before}{consequent}{after}")) == new_squashed;
        if kept_alternate == kept_consequent {
            return None;
        }
        Some(CollapsedTernary {
            condition: condition.trim().to_string(),
            kept_consequent,
            removed_arm: if kept_consequent {
                alternate.trim().to_string()
            } else {
                consequent.trim().to_string()
            },
            kept_arm: if kept_consequent {
                consequent.trim().to_string()
            } else {
                alternate.trim().to_string()
            },
        })
    })
}

/// Whether the `?` at `index` of the masked line is a conditional's `?`: not
/// `?.` (an optional chain, unless a digit follows, as in `a?.5:b`), not one
/// of `??` and not an optional marker. #20260: a marker (`proto?: string`,
/// `(proto?)`, `proto?,`, `proto? = x`, `[string?, number?]`, `{ a?; b? }`)
/// is followed by `:`, `)`, `,`, `=`, `]`, `;` or `}`, none of which can start
/// a conditional's consequent.
fn opens_ternary(masked: &[char], index: usize) -> bool {
    if masked.get(index) != Some(&'?') {
        return false;
    }
    let next = masked.get(index + 1).copied();
    let optional_chain = next == Some('.')
        && !masked
            .get(index + 2)
            .is_some_and(|after| after.is_ascii_digit());
    let previous = index.checked_sub(1).and_then(|at| masked.get(at)).copied();
    let marker = masked
        .get(index + 1..)
        .and_then(|rest| rest.iter().find(|c| !c.is_whitespace()))
        .is_some_and(|c| matches!(c, ':' | ')' | ',' | '=' | ']' | ';' | '}'));
    !optional_chain && next != Some('?') && previous != Some('?') && !marker
}

/// The text before a conditional opens an operand position that takes a whole
/// conditional (`return `, `= `, `=> `, an open bracket, a comma), not the
/// right side of `&&` / `||` / `??`, which bind tighter.
fn opens_conditional(before: &str) -> bool {
    let trimmed = before.trim_end();
    !(trimmed.ends_with("&&") || trimmed.ends_with("||") || trimmed.ends_with("??"))
        && opens_operand(before)
}

/// One condition: balanced, with no top-level conditional, comma, semicolon,
/// assignment or arrow. `&&`, `||` and `??` are conditions.
fn is_condition(condition: &str) -> bool {
    let masked: Vec<char> = ts_mask_literals_and_comments(condition).chars().collect();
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
            '?' if next == Some('?') || previous == Some('?') => {}
            '?' if next == Some('.')
                && !masked
                    .get(index + 2)
                    .is_some_and(|after| after.is_ascii_digit()) => {}
            '?' | ':' | ',' | ';' => return false,
            '=' if !(matches!(previous, Some('=' | '!' | '<' | '>')) || next == Some('=')) => {
                return false;
            }
            _ => {}
        }
    }
    depth == 0
}
