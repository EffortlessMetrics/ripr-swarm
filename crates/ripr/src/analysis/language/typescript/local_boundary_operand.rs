//! A changed comparison that reads a local of the owner (#20482).
//!
//! `if (word.length === 0)` where `let word = ""` is filled by a loop has no
//! call argument that equals the boundary, so asking for one sends the reader
//! after a test ripr can never read. The advice then names the local and says
//! what ripr does not follow. Wording only: no class or stage changes.

use super::probe_shape::{
    TsBoundaryComparison, typescript_boundary_comparison_parts, typescript_boundary_discriminator,
};
use super::related_tests::is_javascript_identifier_char;
use super::{TypeScriptOwner, ts_mask_literals_and_comments};

/// A changed comparison that reads `local`, with the boundary value when the
/// edit has one (`word.length == 1`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalComparison {
    local: String,
    boundary: Option<String>,
}

impl LocalComparison {
    /// The comparison the selected `boundary_text` names, or, when the edit
    /// changes both the operator and the constant (`at !== -1` to `at > 0`)
    /// and so names no boundary, the one comparison of the changed line.
    pub(crate) fn read(
        boundary_text: &str,
        old_line: Option<&str>,
        line: &str,
        owner: &TypeScriptOwner,
    ) -> Option<Self> {
        if let Some(boundary) = typescript_boundary_discriminator(boundary_text) {
            let local = boundary_local(&boundary, owner)?.to_string();
            return Some(Self {
                local,
                boundary: Some(boundary),
            });
        }
        let compared = sole_compared_operand(old_line?, line)?;
        let local = boundary_local(&format!("{compared} == 0"), owner)?.to_string();
        Some(Self {
            local,
            boundary: None,
        })
    }

    /// The fact the repair-packet projection reads.
    pub(crate) fn evidence_line(&self) -> String {
        format!("typescript_boundary_local: {}", self.local)
    }

    /// The missing line.
    pub(crate) fn limitation(&self, owner_name: &str) -> String {
        let local = &self.local;
        match &self.boundary {
            Some(boundary) => format!(
                "Related tests reach `{owner_name}` with a strong oracle, but the changed predicate boundary `{boundary}` reads `{local}`, which `{owner_name}` sets itself; ripr does not follow it back to a call argument, so it cannot say whether a test reaches that boundary."
            ),
            None => format!(
                "Related tests reach `{owner_name}` with a strong oracle, but the changed comparison reads `{local}`, which `{owner_name}` sets itself; ripr does not follow it back to a call argument, so it cannot say whether a test takes a different branch."
            ),
        }
    }

    /// The next step.
    pub(crate) fn next_step(&self, owner_name: &str) -> String {
        let local = &self.local;
        let input = match &self.boundary {
            Some(boundary) => format!("makes `{boundary}` true at the changed line"),
            None => {
                format!("gives `{local}` a value the old and the new comparison treat differently")
            }
        };
        format!(
            "TypeScript preview advisory: `{owner_name}` sets `{local}` itself, so ripr cannot tell which input {input}. Check whether an existing test already uses such an input; if none does, add one with an exact assertion on the result. Confirm it by running the test against the old and the new code: ripr may keep reporting this change after that test is added. No repair packet is emitted."
        )
    }
}

/// The left operand both lines compare, when each holds one comparison and no
/// other condition, and nothing before that operand changed.
fn sole_compared_operand(old: &str, new: &str) -> Option<String> {
    let left = |line: &str| {
        if ["&&", "||", "?"].iter().any(|joiner| line.contains(joiner)) {
            return None;
        }
        match typescript_boundary_comparison_parts(line)? {
            TsBoundaryComparison::Operands { left, .. } => {
                let before = line.split_once(left.as_str())?.0.trim().to_string();
                Some((before, left))
            }
            TsBoundaryComparison::Kind(_) => None,
        }
    };
    let (old, new) = (left(old)?, left(new)?);
    (old == new).then_some(new.1)
}

/// The local of `owner` that an operand of `boundary` (`word.length == 1`)
/// reads. `None` for a `typeof` test, a parameter, an owner whose parameters
/// were not recorded, a name the owner does not declare with `const`, `let`
/// or `var`, and a `const` that only renames a parameter or holds a
/// number, which the boundary witness may follow.
fn boundary_local<'a>(boundary: &'a str, owner: &TypeScriptOwner) -> Option<&'a str> {
    if boundary.starts_with("typeof ") || owner.arity.is_none() {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let (left, right) = boundary.split_once(" == ")?;
    let code = ts_mask_literals_and_comments(source);
    [left, right]
        .into_iter()
        .filter_map(leading_identifier)
        .find(|name| {
            !owner.params.iter().any(|param| param == name)
                && declared_as_computed_local(&code, name, &owner.params)
        })
}

/// The identifier `operand` starts with: `word` in `word.length`.
fn leading_identifier(operand: &str) -> Option<&str> {
    let operand = operand.trim_start_matches(['(', '!', ' ']);
    let end = operand
        .find(|ch| !is_javascript_identifier_char(ch))
        .unwrap_or(operand.len());
    let name = &operand[..end];
    (!name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit())).then_some(name)
}

/// Whether masked `code` declares `name` with `const`, `let` or `var` and
/// gives it a value other than a renamed parameter or a number.
fn declared_as_computed_local(code: &str, name: &str, params: &[String]) -> bool {
    ["const", "let", "var"].iter().any(|keyword| {
        code.match_indices(keyword).any(|(at, _)| {
            let bounded = code[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.');
            let Some(rest) = code[at + keyword.len()..]
                .trim_start()
                .strip_prefix(name)
                .filter(|_| bounded && code[at + keyword.len()..].starts_with(char::is_whitespace))
            else {
                return false;
            };
            if rest.starts_with(is_javascript_identifier_char) {
                return false;
            }
            *keyword != "const" || !followed_initializer(rest, params)
        })
    })
}

/// Whether the text after a `const` name initializes it with a parameter or a
/// number: `= s;`, `: number = 5;`.
fn followed_initializer(rest: &str, params: &[String]) -> bool {
    let line = rest.lines().next().unwrap_or_default();
    let Some((_, value)) = line.split_once('=') else {
        return false;
    };
    let value = value.trim().trim_end_matches(';').trim_end();
    if value.replace('_', "").parse::<f64>().is_ok() {
        return true;
    }
    params.iter().any(|param| param == value)
}

#[cfg(test)]
mod tests;
