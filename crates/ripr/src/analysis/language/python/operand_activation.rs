//! An `and`/`or` operand the strong related calls never activate (#18855,
//! #18856).
//!
//! `return a or b` evaluates `b` only when `a` is falsy, and `if a and b:`
//! takes a different branch from `if a:` only when `a` is truthy and `b` is
//! falsy. A strong exact-value assertion whose every call
//!
//! - makes an unchanged operand to the left of the edited one decide the
//!   chain (truthy under `or`, falsy under `and`), so the edited operand is
//!   never evaluated, or
//! - gives the old and the new chain the same truth value (an added operand
//!   that is truthy under `and`, a rewritten one whose change another
//!   operand masks),
//!
//! passes before and after the edit, so reach plus a strong oracle does not
//! discriminate it.
//!
//! The rule reads one line: `return`, `if`, `elif` or `while` over one chain
//! of a single top-level connective, where the edit rewrites exactly one
//! operand or adds or drops exactly one. Operand values come from the strong
//! related calls the boundary rule reads (`boundary.rs`), through the forms
//! the connective-swap gate evaluates (`connective_swap.rs`) plus
//! `NAME.startswith("lit")` and `NAME.endswith("lit")` on a plain string.
//! It only ever withholds: a mixed chain, a conditional expression, an
//! operand it cannot evaluate, a parameter the body may rebind, a call no
//! row binds, or no call at all, leaves the verdict to the other rules.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{PythonOwnerCallValues, strong_owner_call_values, unrebound_constants};
use super::connective_swap::{Token, operand_truth, plain_string, spellings};
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use crate::domain::OwnerKind;
use rustpython_parser::Tok;

/// Why the edited operand cannot change the chain's value on the read rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PythonOperandInactivity {
    /// An unchanged operand to its left decides the chain in every row.
    NeverEvaluated,
    /// Some row evaluates the edited operand, and the old and the new chain
    /// still take the same value there; every other row never evaluates it.
    SameValue,
}

/// The edited operand, and what the strong related calls make of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PythonOperandEvidence {
    /// The edited operand as spelled on the line that holds it (the new line
    /// for a rewrite or an addition, the old line for a removal).
    pub(super) operand: String,
    /// The operand it replaced, for a rewrite.
    pub(super) replaced: Option<String>,
    /// `and` or `or`.
    pub(super) connective: &'static str,
    pub(super) inactivity: PythonOperandInactivity,
}

impl PythonOperandEvidence {
    /// The truth value that ends the chain early, as a word.
    fn deciding(&self) -> &'static str {
        if self.connective == "or" {
            "true"
        } else {
            "false"
        }
    }

    fn neutral(&self) -> &'static str {
        if self.connective == "or" {
            "false"
        } else {
            "true"
        }
    }

    /// The input a discriminating test needs, as one clause.
    pub(super) fn discriminator(&self, owner: &str) -> String {
        match (self.inactivity, &self.replaced) {
            (PythonOperandInactivity::NeverEvaluated, _) => format!(
                "call `{owner}` with inputs where every operand before `{}` is {}",
                self.operand,
                self.neutral(),
            ),
            (PythonOperandInactivity::SameValue, Some(replaced)) => format!(
                "call `{owner}` with inputs where `{replaced}` and `{}` differ and every other operand is {}",
                self.operand,
                self.neutral(),
            ),
            (PythonOperandInactivity::SameValue, None) => format!(
                "call `{owner}` with inputs where `{}` is {} and every other operand is {}",
                self.operand,
                self.deciding(),
                self.neutral(),
            ),
        }
    }

    /// What the read rows do, as one clause.
    pub(super) fn observed(&self) -> String {
        match self.inactivity {
            PythonOperandInactivity::NeverEvaluated => format!(
                "every strong related call lets an operand before `{}` decide the `{}` chain, so `{}` is never evaluated",
                self.operand, self.connective, self.operand
            ),
            PythonOperandInactivity::SameValue => format!(
                "every strong related call gives the `{}` chain the same value before and after the edit",
                self.connective
            ),
        }
    }
}

struct Chain {
    /// The statement keyword is `return`: the chain's value, not only its
    /// truth, leaves the owner.
    returns: bool,
    connective: Option<&'static str>,
    operands: Vec<Vec<Token>>,
}

struct Edit {
    old: Chain,
    new: Chain,
    /// Where the edited operand sits in `holder`'s chain; every operand
    /// before it is the same on both lines.
    index: usize,
    /// The edit rewrites an operand (both chains hold `index`); otherwise it
    /// adds or drops it.
    rewritten: bool,
    /// The edited operand sits on the new line (a rewrite or an addition).
    on_new: bool,
}

/// Evidence that no strong related call activates the one edited operand,
/// or None when any call may, or the line is not a shape the rule reads.
pub(super) fn python_operand_evidence(
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonOperandEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    let edit = edited_operand(old_line, new_line)?;
    let connective = edit.new.connective.or(edit.old.connective)?;
    // The value that ends the chain early: truthy under `or`, falsy under
    // `and`.
    let deciding = connective == "or";
    // `return a and b` hands back an operand, not its truth: equal truth is
    // an equal result only when every operand is a bool.
    let truth_is_value = !edit.new.returns
        || edit
            .old
            .operands
            .iter()
            .chain(&edit.new.operands)
            .all(|operand| is_bool(operand));
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let mut evaluated = false;
    for row in &rows {
        // An unread operand on the way may raise or decide either way.
        let (old_at, old_value) = decided(&edit.old, deciding, row, owner, &constants)?;
        let (new_at, new_value) = decided(&edit.new, deciding, row, owner, &constants)?;
        if old_at < edit.index && new_at == old_at {
            continue;
        }
        if !truth_is_value || old_value != new_value {
            return None;
        }
        evaluated = true;
    }
    let (holder, other) = if edit.on_new {
        (&edit.new, &edit.old)
    } else {
        (&edit.old, &edit.new)
    };
    Some(PythonOperandEvidence {
        operand: spelled(holder.operands.get(edit.index)?),
        replaced: edit
            .rewritten
            .then(|| {
                other
                    .operands
                    .get(edit.index)
                    .map(|operand| spelled(operand))
            })
            .flatten(),
        connective,
        inactivity: if evaluated {
            PythonOperandInactivity::SameValue
        } else {
            PythonOperandInactivity::NeverEvaluated
        },
    })
}

/// Where one row stops evaluating the chain and the truth value it has
/// there: the first operand with the deciding value, or the last operand.
fn decided(
    chain: &Chain,
    deciding: bool,
    row: &PythonOwnerCallValues,
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
) -> Option<(usize, bool)> {
    let mut last = None;
    for (index, operand) in chain.operands.iter().enumerate() {
        let value = truth(operand, row, owner, constants)?;
        last = Some((index, value));
        if value == deciding {
            break;
        }
    }
    last
}

/// The old and the new chain and the one operand the edit touches; None
/// when the lines differ in any other way.
fn edited_operand(old_line: &str, new_line: &str) -> Option<Edit> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let old_tokens = spellings(old_line)?;
    let new_tokens = spellings(new_line)?;
    if old_tokens.first().map(|(tok, _)| tok) != new_tokens.first().map(|(tok, _)| tok) {
        return None;
    }
    let old = chain(&old_tokens)?;
    let new = chain(&new_tokens)?;
    let same = |a: &[Token], b: &[Token]| {
        a.len() == b.len() && a.iter().zip(b).all(|(left, right)| left.1 == right.1)
    };
    if old.operands.len() == new.operands.len() {
        if old.connective != new.connective || new.operands.len() < 2 {
            return None;
        }
        let differing: Vec<usize> = (0..new.operands.len())
            .filter(|&i| !same(&old.operands[i], &new.operands[i]))
            .collect();
        let [index] = differing.as_slice() else {
            return None;
        };
        return Some(Edit {
            old,
            new,
            index: *index,
            rewritten: true,
            on_new: true,
        });
    }
    let on_new = new.operands.len() == old.operands.len() + 1;
    if !on_new && old.operands.len() != new.operands.len() + 1 {
        return None;
    }
    let (long, short) = if on_new { (&new, &old) } else { (&old, &new) };
    if short.connective.is_some() && short.connective != long.connective {
        return None;
    }
    let index = (0..long.operands.len()).find(|&skip| {
        long.operands
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, operand)| operand)
            .zip(&short.operands)
            .all(|(a, b)| same(a, b))
    })?;
    Some(Edit {
        old,
        new,
        index,
        rewritten: false,
        on_new,
    })
}

/// One statement line as a chain of operands joined by one top-level
/// connective; a line with no connective is a chain of one.
fn chain(tokens: &[Token]) -> Option<Chain> {
    let (returns, body) = match tokens.split_first()? {
        ((Tok::Return, _), rest) => (true, rest),
        ((Tok::If | Tok::Elif | Tok::While, _), rest) => match rest.split_last()? {
            ((Tok::Colon, _), body) => (false, body),
            _ => return None,
        },
        _ => return None,
    };
    let mut depth = 0usize;
    let mut connective = None;
    let mut operands = vec![Vec::new()];
    for token in body {
        match &token.0 {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.checked_sub(1)?,
            // A conditional expression, lambda, tuple or walrus at the top
            // level is not a plain chain.
            Tok::If | Tok::Else | Tok::Lambda | Tok::Comma | Tok::ColonEqual | Tok::Colon
                if depth == 0 =>
            {
                return None;
            }
            Tok::And | Tok::Or if depth == 0 => {
                let this = if token.0 == Tok::And { "and" } else { "or" };
                if connective.is_some_and(|seen| seen != this) {
                    return None;
                }
                connective = Some(this);
                operands.push(Vec::new());
                continue;
            }
            _ => {}
        }
        operands.last_mut()?.push(token.clone());
    }
    if depth != 0 || operands.iter().any(Vec::is_empty) {
        return None;
    }
    Some(Chain {
        returns,
        connective,
        operands,
    })
}

fn spelled(operand: &[Token]) -> String {
    let mut text = String::new();
    for (index, (tok, spelling)) in operand.iter().enumerate() {
        let tight_before = matches!(tok, Tok::Dot | Tok::Lpar | Tok::Rpar | Tok::Comma);
        let tight_after = index > 0 && matches!(operand[index - 1].0, Tok::Dot | Tok::Lpar);
        if index > 0 && !tight_before && !tight_after {
            text.push(' ');
        }
        text.push_str(spelling);
    }
    text
}

/// `NAME.startswith("lit")` or `NAME.endswith("lit")`, as (name, method,
/// literal).
fn affix_test(operand: &[Token]) -> Option<(&str, &str, &str)> {
    match operand {
        [
            (Tok::Name { .. }, name),
            (Tok::Dot, _),
            (Tok::Name { .. }, method),
            (Tok::Lpar, _),
            (Tok::String { .. }, literal),
            (Tok::Rpar, _),
        ] if method == "startswith" || method == "endswith" => Some((name, method, literal)),
        _ => None,
    }
}

/// The operand is a bool whatever its inputs: `not ...`, a comparison, or a
/// string affix test.
fn is_bool(operand: &[Token]) -> bool {
    let mut depth = 0usize;
    let compares = operand.iter().any(|(tok, _)| {
        match tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
            && matches!(
                tok,
                Tok::Less
                    | Tok::LessEqual
                    | Tok::Greater
                    | Tok::GreaterEqual
                    | Tok::EqEqual
                    | Tok::NotEqual
            )
    });
    compares || matches!(operand.first(), Some((Tok::Not, _))) || affix_test(operand).is_some()
}

/// The truth value one operand takes in one call row; None when the rule
/// cannot read it.
fn truth(
    operand: &[Token],
    row: &PythonOwnerCallValues,
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    if let [(Tok::Not, _), rest @ ..] = operand
        && rest.len() > 1
    {
        return truth(rest, row, owner, constants).map(|value| !value);
    }
    if let Some((name, method, literal)) = affix_test(operand) {
        let is_parameter = owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name);
        if !is_parameter || !owner.term_facts.is_stable_parameter(name) {
            return None;
        }
        let value = plain_string(row.values.get(name)?)?;
        let affix = plain_string(literal)?;
        return Some(if method == "startswith" {
            value.starts_with(&affix)
        } else {
            value.ends_with(&affix)
        });
    }
    let text = operand
        .iter()
        .map(|(_, spelling)| spelling.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    operand_truth(&text, row, owner, constants)
}
