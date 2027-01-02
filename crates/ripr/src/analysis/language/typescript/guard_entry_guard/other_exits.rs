//! Exits before the changed line that are not a plain `if (c) return`
//! (#23209): an `else` arm, an `else if` arm and a `switch` clause.
//!
//! Each becomes one condition a call must meet to get past it. A loop body is
//! not read, because its count is not known, and neither is a `try` block: a
//! statement before the `return` may throw into the `catch`, after which the
//! changed line runs.

use super::{
    Block, GuardCondition, PriorExits, contains_word, is_identifier_char, is_literal_label,
    line_statements, starts_exit, word_offsets,
};

/// The last statement of `span`, whose earlier ones end at a line break.
pub(super) fn last_piece(masked: &[char], span: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let text = &masked[span.clone()];
    line_statements(text)
        .into_iter()
        .rfind(|piece| text[piece.clone()].iter().any(|c| !c.is_whitespace()))
        .map_or(span.clone(), |piece| {
            span.start + piece.start..span.start + piece.end
        })
}

/// What a call needs to get past an `else { .. return }` or
/// `else if (b) { .. return }` arm of a first-level `if`: one of the earlier
/// conditions, or `b` being false. `taken` are the conditions of the arm,
/// `skipped` those a following `else` inherits.
pub(super) fn else_arm(
    stack: &[Block],
    masked_header: &str,
    taken: &[GuardCondition],
    skipped: &[GuardCondition],
) -> Option<Vec<GuardCondition>> {
    if stack.len() != 1 || stack[0].switch.is_some() {
        return None;
    }
    let rest = masked_header.trim().strip_prefix("else")?;
    if rest.trim().is_empty() {
        return one_holds(taken, None);
    }
    let (last, earlier) = skipped.split_last()?;
    (!rest.starts_with(is_identifier_char) && taken.len() == skipped.len())
        .then(|| one_holds(earlier, Some(last)))
        .flatten()
}

/// An arm with `break out` may leave a labeled `if` before its own last
/// statement, so it is no exit.
pub(super) fn drop_arm_left_by_label(stack: &mut [Block], masked: &[char]) {
    if let Some(block) = stack.last_mut()
        && block.exit.is_some()
        && leaves_by_label(&masked[block.opened_at..].iter().collect::<String>())
    {
        block.exit = None;
    }
}

fn leaves_by_label(masked: &str) -> bool {
    word_offsets(masked, "break").into_iter().any(|at| {
        masked[at + "break".len()..]
            .trim_start_matches([' ', '\t'])
            .starts_with(is_identifier_char)
    })
}

/// `(a) || (b)` for earlier conditions that were all false when the arm ran,
/// and `|| !(c)` for the arm's own one.
fn one_holds(
    earlier: &[GuardCondition],
    own: Option<&GuardCondition>,
) -> Option<Vec<GuardCondition>> {
    let first = earlier.first()?;
    if earlier.iter().any(|condition| condition.want) {
        return None;
    }
    let text = if earlier.len() == 1 && own.is_none() {
        first.text.clone()
    } else {
        earlier
            .iter()
            .map(|condition| format!("({})", condition.text))
            .chain(own.map(|condition| format!("!({})", condition.text)))
            .collect::<Vec<_>>()
            .join(" || ")
    };
    Some(vec![GuardCondition {
        text,
        want: true,
        entry_prefix: first.entry_prefix.clone(),
        ..GuardCondition::default()
    }])
}

impl PriorExits {
    /// `else return x;` after a first-level `if (a) { .. }`: `chain` holds
    /// the conditions that `else` inherits.
    pub(super) fn other_statement(
        &mut self,
        stack: &[Block],
        masked: &[char],
        chain: Option<&[GuardCondition]>,
    ) {
        let (Some(chain), [body]) = (chain, stack) else {
            return;
        };
        let statement: String = masked.iter().collect();
        let exits = statement
            .trim()
            .strip_prefix("else")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace) && starts_exit(rest));
        if exits && body.switch.is_none() {
            self.push_exits(one_holds(chain, None));
        }
    }

    /// The clause `case 'a': .. return x;` of a first-level `switch (d)`,
    /// whose text ends `masked`: a line after the `switch` runs only for
    /// another `d`. A line in a later clause is told by its own label.
    pub(super) fn clause(block: &mut Block, masked: &[char], original: &[char]) {
        let Some(text) = &block.case_cond else {
            return;
        };
        let masked: String = masked[block.opened_at..].iter().collect();
        let original: String = original[block.opened_at..].iter().collect();
        if clause_always_exits(&masked, &original) {
            let condition = GuardCondition {
                text: text.clone(),
                want: false,
                early_exit: true,
                ..GuardCondition::default()
            };
            block.clause_exits.push(condition);
        }
    }

    fn push_exits(&mut self, conditions: Option<Vec<GuardCondition>>) {
        self.conditions.extend(
            conditions
                .into_iter()
                .flatten()
                .map(|condition| GuardCondition {
                    early_exit: true,
                    ..condition
                }),
        );
    }
}

/// Whether the last clause of a switch body is the one its label selects, with
/// no `break` that leaves it before its last statement. A label that is no
/// literal may equal a later one, so every label must be a literal.
fn clause_always_exits(masked: &str, original: &str) -> bool {
    let labels = word_offsets(masked, "case");
    let literal = labels.iter().all(|at| {
        let label = at + "case".len();
        masked[label..].find(':').is_some_and(|colon| {
            original
                .get(label..label + colon)
                .is_some_and(|text| is_literal_label(text.trim()))
        })
    });
    let clause = labels.last().map(|at| &masked[*at..]);
    literal
        && !leaves_by_label(masked)
        && clause.is_some_and(|clause| !contains_word(clause, "break"))
}
