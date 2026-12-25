//! A one-line edit whose only change is the literal key of a lookup with a
//! fallback (#20684).
//!
//! `kwargs.get("pad", 0)` to `kwargs.get("padx", 0)` gives a different
//! result only when the mapping holds one of the two keys. A strong related
//! test whose every owner call supplies neither passes before and after the
//! edit, because both lookups return the fallback.
//!
//! The mapping is either the owner's `**kwargs`, which holds just the
//! keywords the call passes beyond the named parameters, or a parameter the
//! call binds to a dict display with scalar keys. A call the reader cannot
//! bind, or one that supplies either key, leaves the verdict to the other
//! rules.

use super::{PythonCallVariantEvidence, Token, key_present, spellings};
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::boundary::{
    CAPTURED_KEYWORDS, PARAMETRIZE_ROW_MARKER, literals_equal, strong_owner_call_values,
};
use crate::analysis::language::python::discriminators::python_string_literal_value;
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::term_activation::code_mention_count;
use rustpython_parser::{Mode, Tok, lexer::lex};

/// `<mapping>.<method>(<key>[, <fallback>])` before and after the edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChangedKey {
    pub(super) mapping: String,
    method: String,
    pub(super) old: String,
    pub(super) new: String,
}

impl ChangedKey {
    /// The changed lookup when the key literal of one `get` or `pop` on a
    /// bare name is the only token the edit changes. `pop` needs a fallback:
    /// without one a missing key raises, and the message names the key.
    pub(super) fn of(old_line: &str, new_line: &str) -> Option<Self> {
        let indent = |line: &str| line.len() - line.trim_start().len();
        if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
            return None;
        }
        let old = spellings(old_line)?;
        let new = spellings(new_line)?;
        if old.len() != new.len() {
            return None;
        }
        let mut differing =
            (0..new.len()).filter(|&i| old[i].0 != new[i].0 || old[i].1 != new[i].1);
        let at = differing.next()?;
        if differing.next().is_some() || at < 4 {
            return None;
        }
        let [
            (Tok::Name { .. }, mapping),
            (Tok::Dot, _),
            (Tok::Name { .. }, method),
            (Tok::Lpar, _),
        ] = new.get(at - 4..at)?
        else {
            return None;
        };
        let attribute = at >= 5 && new[at - 5].0 == Tok::Dot;
        let fallback = match new.get(at + 1)?.0 {
            Tok::Comma => true,
            Tok::Rpar => false,
            _ => return None,
        };
        let lookup = method == "get" || (method == "pop" && fallback);
        let key =
            |token: &Token| matches!(&token.0, Tok::String { kind, .. } if !kind.is_any_fstring());
        (!attribute
            && lookup
            && key(&old[at])
            && key(&new[at])
            && literals_equal(&old[at].1, &new[at].1) == Some(false))
        .then(|| Self {
            mapping: mapping.clone(),
            method: method.clone(),
            old: old[at].1.clone(),
            new: new[at].1.clone(),
        })
    }

    /// Evidence that no strong related call supplies either key, or None.
    pub(super) fn evidence(
        self,
        (line, new_line): (usize, &str),
        owner: &PythonOwner,
        owner_source: Option<&str>,
        related_candidates: &[PythonRelatedCandidate<'_>],
        focus: &PythonAssertionFocus,
    ) -> Option<PythonCallVariantEvidence> {
        let is_parameter = owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == self.mapping);
        let slot = if is_parameter {
            // The body must not reach the dict before the changed line, so
            // the lookup sees the keys the test passed.
            if !owner.term_facts.is_stable_parameter(&self.mapping)
                || owner.term_facts.first_mention_line(&self.mapping) != Some(line)
                || code_mention_count(new_line, &self.mapping) != 1
            {
                return None;
            }
            self.mapping.as_str()
        } else {
            if !captures_only_call_keywords(owner, owner_source?, &self.mapping) {
                return None;
            }
            CAPTURED_KEYWORDS
        };
        let rows = strong_owner_call_values(owner, related_candidates, focus)?;
        if rows.is_empty() {
            return None;
        }
        for row in &rows {
            // The test body may change a parametrized dict before the call;
            // the keyword names of a call are always spelled in it.
            if is_parameter && row.text.contains(PARAMETRIZE_ROW_MARKER) {
                return None;
            }
            let keys = row.dict_keys.get(slot)?;
            if key_present(keys, &self.old)? || key_present(keys, &self.new)? {
                return None;
            }
        }
        let discriminator = match (keyword(&self.old), keyword(&self.new)) {
            (Some(old), Some(new)) if !is_parameter => format!("the keyword `{old}` or `{new}`"),
            _ => format!(
                "`{}` with the key {} or {}",
                self.mapping, self.old, self.new
            ),
        };
        Some(PythonCallVariantEvidence {
            old_call: format!("{}.{}({})", self.mapping, self.method, self.old),
            new_call: format!("{}.{}({})", self.mapping, self.method, self.new),
            discriminator,
        })
    }
}

/// The name a call can pass this key literal under.
fn keyword(literal: &str) -> Option<String> {
    let name = python_string_literal_value(literal)?;
    (name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
    .then_some(name)
}

/// Whether `mapping` is the owner's `**` parameter and holds no key at the
/// changed line that the call did not pass: nothing wraps the owner, and the
/// body only reads the mapping, takes keys out of it, or unpacks it.
fn captures_only_call_keywords(owner: &PythonOwner, source: &str, mapping: &str) -> bool {
    let wrapped = owner.decorators.iter().any(|decorator| {
        !matches!(
            decorator.trim_start_matches('@').trim(),
            "classmethod" | "staticmethod"
        )
    });
    !wrapped
        && owner_tokens(owner, source).is_some_and(|tokens| {
            let Some(body) = body_after_capture(&tokens, mapping) else {
                return false;
            };
            // A nested scope can declare the name again.
            !body
                .iter()
                .any(|(tok, _)| matches!(tok, Tok::Def | Tok::Class | Tok::Lambda))
                && (0..body.len()).all(|at| {
                    !matches!(&body[at], (Tok::Name { .. }, name) if name == mapping)
                        || adds_no_key(body, at)
                })
        })
}

/// The owner's tokens, its own indentation removed.
fn owner_tokens(owner: &PythonOwner, source: &str) -> Option<Vec<Token>> {
    let lines: Vec<&str> = source
        .lines()
        .skip(owner.start_line.checked_sub(1)?)
        .take((owner.end_line + 1).checked_sub(owner.start_line)?)
        .collect();
    let first = lines.first()?;
    let indent = first.get(..first.len() - first.trim_start().len())?;
    let text = lines
        .iter()
        .map(|line| line.strip_prefix(indent).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    lex(&text, Mode::Module)
        .map(|result| {
            let (tok, range) = result.ok()?;
            let spelled = text.get(usize::from(range.start())..usize::from(range.end()))?;
            Some((tok, spelled.to_string()))
        })
        .collect()
}

/// The body tokens of a `def` whose signature declares `**<mapping>`.
fn body_after_capture<'a>(tokens: &'a [Token], mapping: &str) -> Option<&'a [Token]> {
    let start = tokens.iter().position(|(tok, _)| *tok == Tok::Def)?;
    let mut depth = 0usize;
    let mut captured = false;
    for (at, (tok, _)) in tokens.iter().enumerate().skip(start) {
        match tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.checked_sub(1)?,
            Tok::DoubleStar if depth == 1 => {
                captured |= matches!(tokens.get(at - 1), Some((Tok::Lpar | Tok::Comma, _)))
                    && matches!(tokens.get(at + 1), Some((Tok::Name { .. }, name)) if name == mapping);
            }
            Tok::Colon if depth == 0 => {
                return captured.then(|| tokens.get(at + 1..)).flatten();
            }
            _ => {}
        }
    }
    None
}

/// Whether this mention of the mapping can put no key into it: a reading or
/// removing method call, a `**` unpack, a membership or truth test.
fn adds_no_key(body: &[Token], at: usize) -> bool {
    if let Some((Tok::Dot, _)) = body.get(at + 1) {
        return matches!(body.get(at + 2), Some((Tok::Name { .. }, method))
            if matches!(method.as_str(), "get" | "pop" | "keys" | "values" | "items" | "copy"))
            && matches!(body.get(at + 3), Some((Tok::Lpar, _)));
    }
    let before = at.checked_sub(1).and_then(|before| body.get(before));
    let after = body.get(at + 1);
    matches!(before, Some((Tok::DoubleStar, _)))
        || matches!(before, Some((Tok::In | Tok::If | Tok::Elif | Tok::Not, _)))
            && matches!(
                after,
                Some((Tok::Colon | Tok::And | Tok::Or | Tok::Newline, _))
            )
}
