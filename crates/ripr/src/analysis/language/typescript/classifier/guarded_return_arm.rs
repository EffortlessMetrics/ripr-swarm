//! #20446: a changed `return` inside an `if` arm, for RIPR-SPEC-0243 rule 18.
//!
//! `if (type === 'string') { return input.slice(0, 100); }` is not run by
//! `show(1)`, so an assertion on that call passes on both versions. Rule 18
//! asks for every asserted call to give the same value before and after the
//! edit; a call that provably skips the arm does so without evaluating the
//! returned expression. Conditions are read by `guard_entry_guard`, which
//! answers only on proof. This only withdraws credit.

use super::super::guard_entry_guard::{
    CallInputs, GuardCondition, call_excludes_arm, enclosing_conditions, parameter_defaults,
};
use super::*;

/// The conditions a call must meet to run the changed `return`.
pub(super) struct GuardedArm<'o> {
    owner: &'o TypeScriptOwner,
    source: &'o str,
    defaults: Vec<bool>,
    conditions: Vec<GuardCondition>,
}

impl<'o> GuardedArm<'o> {
    /// `None` when the line sits under no readable condition, or the module
    /// names the owner again: a recursive call could run the line with an
    /// input the test does not show.
    pub(super) fn read(
        line: usize,
        line_text: &str,
        owner: &'o TypeScriptOwner,
        workspace_root: Option<&Path>,
    ) -> Option<Self> {
        let source = owner.source_text.as_deref()?;
        let mut conditions = enclosing_conditions(source, owner.start_line, line, line_text)?;
        let root = workspace_root?;
        if !owner_module_names_owner_once(owner, root)
            && !owner_module_names_owner_once_beside_properties(owner, root, &owner.params)
        {
            return None;
        }
        for condition in &mut conditions {
            if let Some(text) =
                with_typeof_local_written_out(source, &condition.text, &owner.params)
            {
                condition.write_out(text);
            }
        }
        Some(Self {
            owner,
            source,
            defaults: parameter_defaults(source, &owner.params)?,
            conditions,
        })
    }

    /// Whether a call with `arguments` in `test_file` provably never runs the line.
    pub(super) fn skipped_by(&self, arguments: &[String], test_file: &Path) -> bool {
        // A test can bind these names to a value of its own.
        let nameable =
            |argument: &String| matches!(argument.trim(), "undefined" | "NaN" | "Infinity");
        !arguments.iter().any(nameable)
            && call_excludes_arm(
                &CallInputs {
                    owner_source: self.source,
                    params: &self.owner.params,
                    defaults: &self.defaults,
                    options: &[],
                    arguments,
                    test_file,
                },
                &self.conditions,
            )
    }
}

/// `type === 'string'` as `typeof input === 'string'` when the owner binds
/// `const type = typeof input;` once and declares no other `type`. `None`
/// when the condition names no such local.
fn with_typeof_local_written_out(
    source: &str,
    condition: &str,
    params: &[String],
) -> Option<String> {
    let masked = ts_mask_literals_and_comments(source);
    let masked_condition = ts_mask_literals_and_comments(condition);
    if masked_condition.len() != condition.len() {
        return None;
    }
    let lines: Vec<&str> = masked.lines().map(str::trim).collect();
    lines.iter().enumerate().find_map(|(at, line)| {
        let (local, value) = line.strip_prefix("const ")?.split_once('=')?;
        let local = local.trim();
        let value = value.trim();
        let ended = value.strip_suffix(';');
        if ended.is_none() && !starts_a_statement(lines.get(at + 1..)?) {
            return None;
        }
        let param = ended.unwrap_or(value).strip_prefix("typeof ")?.trim();
        if !is_bare_identifier(local)
            || !params.iter().any(|name| name == param)
            || params.iter().any(|name| name == local)
            || declarations_of(&masked, local) != 1
        {
            return None;
        }
        let mentions = word_offsets(&masked_condition, local);
        if mentions.is_empty() {
            return None;
        }
        let mut text = condition.to_string();
        for at in mentions.into_iter().rev() {
            text.replace_range(at..at + local.len(), &format!("typeof {param}"));
        }
        Some(text)
    })
}

/// Whether the first line with code in `rest` starts a statement of its own, so
/// a line above it without a `;` ends there. An operator, a bracket or a
/// template continues that line instead.
fn starts_a_statement(rest: &[&str]) -> bool {
    rest.iter()
        .find(|line| !line.is_empty())
        .is_some_and(|line| {
            let word = line
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .next()
                .unwrap_or_default();
            line.starts_with('}')
                || !(word.is_empty() || matches!(word, "in" | "instanceof" | "as"))
        })
}

/// How often `masked` may declare `name`: every mention that is not read as
/// an operand counts, so an unread form of declaration refuses.
fn declarations_of(masked: &str, name: &str) -> usize {
    word_offsets(masked, name)
        .into_iter()
        .filter(|at| {
            let before = masked[..*at].trim_end();
            let word: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                .collect();
            let word: String = word.chars().rev().collect();
            matches!(
                word.as_str(),
                "const" | "let" | "var" | "function" | "class" | "enum" | "catch"
            ) || before.ends_with([',', '{', '['])
        })
        .count()
}

fn word_offsets(text: &str, word: &str) -> Vec<usize> {
    let part_of_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(|at| {
            !text[..*at].ends_with(part_of_word)
                && !text[at + word.len()..]
                    .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
        })
        .collect()
}

/// #20446: the length in a `.slice(0, N)` / `.substring(0, N)` /
/// `.substr(0, N)` call the edit adds, for the advice to name.
pub(super) fn added_length_limit(old: &str, new: &str) -> Option<u32> {
    let limits = |text: &str| -> Vec<u32> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        [".slice(0,", ".substring(0,", ".substr(0,"]
            .iter()
            .flat_map(|call| {
                compact
                    .match_indices(call)
                    .filter_map(|(at, _)| {
                        compact[at + call.len()..]
                            .split_once(')')?
                            .0
                            .parse::<u32>()
                            .ok()
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    match (limits(old).as_slice(), limits(new).as_slice()) {
        ([], [limit]) => Some(*limit),
        _ => None,
    }
}
