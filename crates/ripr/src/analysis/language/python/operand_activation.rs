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
//! operand or adds or drops exactly one. The chain may sit in `bool(...)`,
//! `not (...)` or plain parentheses, the same on both sides (#21863). Operand values come from the strong
//! related calls the boundary rule reads (`boundary.rs`), through the forms
//! the connective-swap gate evaluates (`connective_swap.rs`) plus
//! `NAME.startswith("lit")` and `NAME.endswith("lit")` on a plain string.
//! It only ever withholds: a mixed chain, a conditional expression, an
//! operand it cannot evaluate, a parameter the body may rebind, a call no
//! row binds, or no call at all, leaves the verdict to the other rules.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    PythonOwnerCallValues, other_owner_call_values, strong_owner_call_values, unrebound_constants,
};
use super::connective_swap::{Token, operand_truth, plain_string, spellings};
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use crate::domain::OwnerKind;
use rustpython_parser::{Mode, Tok, lexer::lex};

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
    /// Only the truth of the chain matters, and an edited operand is not a
    /// bool: two values that differ may still read the same.
    by_truth: bool,
    /// The chain sits in `bool(...)`, `not (...)` or parentheses. The caller
    /// then also checks that every path to the owner is a direct call.
    pub(super) wrapped: bool,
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

    /// The input a discriminating test needs, as one clause. It is the whole
    /// requirement whether or not the read rows evaluate the edited operand:
    /// evaluating it is not enough while both versions of it agree.
    pub(super) fn discriminator(&self, owner: &str) -> String {
        match &self.replaced {
            Some(replaced) => format!(
                "call `{owner}` with inputs where {} and every other operand is {}",
                if self.by_truth {
                    format!("exactly one of `{replaced}` and `{}` is true", self.operand)
                } else {
                    format!("`{replaced}` and `{}` differ", self.operand)
                },
                self.neutral(),
            ),
            None => format!(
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
    /// The chain sits in `bool(...)` or `not (...)`, so only its truth leaves
    /// the statement (#21863).
    truth_only: bool,
    /// The chain sits in a wrapper of any kind.
    wrapped: bool,
}

/// What encloses a whole chain (#21863).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    /// `(a or b)`
    Group,
    /// `not (a or b)`
    Not,
    /// `bool(a or b)`
    Bool,
}

/// Evidence that no strong related call activates the one edited operand,
/// or None when any call may, or the line is not a shape the rule reads.
pub(super) fn python_operand_evidence(
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonOperandEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    let edit = edited_operand(old_line, new_line, || {
        owner_source.is_some_and(bool_is_builtin)
    })?;
    let connective = edit.new.connective.or(edit.old.connective)?;
    // The value that ends the chain early: truthy under `or`, falsy under
    // `and`.
    let deciding = connective == "or";
    // `return a and b` hands back an operand, not its truth: equal truth is
    // an equal result only when every operand is a bool.
    let truth_is_value = !edit.new.returns
        || edit.truth_only
        || edit
            .old
            .operands
            .iter()
            .chain(&edit.new.operands)
            .all(|operand| is_bool(operand));
    let mut rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    if edit.wrapped {
        // `assert not check(0, 5)` pins a `bool(...)` as well as an exact
        // check does, so a call beside a weaker assertion counts too.
        rows.extend(other_owner_call_values(owner, related_candidates, focus)?);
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
    let replaced = edit
        .rewritten
        .then(|| other.operands.get(edit.index))
        .flatten();
    let by_truth = (edit.truth_only || !edit.new.returns)
        && replaced.is_some_and(|replaced| {
            !is_bool(replaced)
                || !holder
                    .operands
                    .get(edit.index)
                    .is_some_and(|new| is_bool(new))
        });
    Some(PythonOperandEvidence {
        operand: spelled(holder.operands.get(edit.index)?),
        replaced: replaced.map(|operand| spelled(operand)),
        by_truth,
        wrapped: edit.wrapped,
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

/// Whether every `bool` the module spells is the builtin. Each spelling must
/// sit where it can only be read: an annotation, a call `bool(..)`, inside a
/// call's arguments, or on the right of an assignment. Any other place (a
/// target, a parameter, an import, a `case` pattern, an attribute, the name in
/// a string) may rebind it and answers false, as does a star import.
fn bool_is_builtin(source: &str) -> bool {
    let Ok(tokens) = lex(source, Mode::Module)
        .map(|token| token.map(|(tok, _)| tok))
        .collect::<Result<Vec<_>, _>>()
    else {
        return false;
    };
    tokens
        .split(|tok| matches!(tok, Tok::Newline | Tok::Semi | Tok::Indent | Tok::Dedent))
        .all(statement_only_reads_bool)
}

/// [`bool_is_builtin`] for the tokens of one statement.
fn statement_only_reads_bool(statement: &[Tok]) -> bool {
    /// Where the current token sits.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum At {
        /// The names that start a statement, `flag` or `self.flag`.
        Target,
        Body,
        /// `def name`, before the parameter list opens.
        Header,
        Parameters,
        /// `flag: bool` and `-> bool`.
        Annotation,
        /// `(flag: bool)`
        ParameterAnnotation,
    }
    let star_import =
        matches!(statement.first(), Some(Tok::From)) && matches!(statement.last(), Some(Tok::Star));
    if star_import {
        return false;
    }
    let is_bool = |tok: &Tok| matches!(tok, Tok::Name { name } if name == "bool");
    // A string on its own is documentation.
    let documents = statement
        .iter()
        .all(|tok| matches!(tok, Tok::String { .. }));
    // `case Flag(bool):` captures; `lambda bool:` and `for bool in` bind.
    let pattern = matches!(statement.first(), Some(Tok::Case));
    let binder = statement
        .iter()
        .any(|tok| matches!(tok, Tok::Lambda | Tok::For));
    let last_assignment = {
        let mut depth = 0usize;
        let mut last = None;
        for (index, tok) in statement.iter().enumerate() {
            match tok {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
                Tok::Equal if depth == 0 => last = Some(index),
                _ => {}
            }
        }
        last
    };
    let mut at = At::Target;
    // The open brackets, and whether each holds a call's arguments.
    let mut open: Vec<bool> = Vec::new();
    for (index, tok) in statement.iter().enumerate() {
        let before = index.checked_sub(1).and_then(|at| statement.get(at));
        let after = statement.get(index + 1);
        let annotates = matches!(at, At::Annotation | At::ParameterAnnotation);
        match tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => {
                let parameters = at == At::Header && open.is_empty() && *tok == Tok::Lpar;
                let call = !parameters
                    && at != At::Header
                    && *tok == Tok::Lpar
                    && matches!(before, Some(Tok::Name { .. } | Tok::Rpar | Tok::Rsqb));
                open.push(call);
                if parameters {
                    at = At::Parameters;
                } else if at == At::Target {
                    at = At::Body;
                }
            }
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                open.pop();
                if open.is_empty() && matches!(at, At::Parameters | At::ParameterAnnotation) {
                    at = At::Body;
                }
            }
            Tok::Def => at = At::Header,
            Tok::Rarrow => at = At::Annotation,
            Tok::Colon if at == At::Target => at = At::Annotation,
            Tok::Colon if at == At::Parameters && open.len() == 1 => at = At::ParameterAnnotation,
            Tok::Colon | Tok::Equal if at == At::Annotation && open.is_empty() => at = At::Body,
            Tok::Comma | Tok::Equal if at == At::ParameterAnnotation && open.len() == 1 => {
                at = At::Parameters;
            }
            Tok::Name { .. } if is_bool(tok) => {
                // `flag: bool = False` assigns to `flag`.
                let rebinds = matches!(after, Some(Tok::ColonEqual))
                    || (matches!(after, Some(Tok::Equal)) && !annotates);
                let called = matches!(after, Some(Tok::Lpar))
                    && !matches!(before, Some(Tok::Def | Tok::Class | Tok::Dot));
                let argument = open.contains(&true) && !matches!(before, Some(Tok::Dot));
                let default = at == At::Parameters
                    && matches!(before, Some(Tok::Equal))
                    && matches!(after, Some(Tok::Comma | Tok::Rpar));
                let assigned = last_assignment.is_some_and(|assignment| assignment < index)
                    && !matches!(before, Some(Tok::Dot));
                let read = annotates
                    || (!pattern && called)
                    || (!pattern && !binder && (argument || assigned))
                    || (!binder && default);
                if rebinds || !read {
                    return false;
                }
            }
            // `globals()["bool"]`, `setattr(module, "bool", ..)`,
            // `patch("builtins.bool")`, and code held in a string.
            Tok::String { value, .. } if !documents && !annotates => {
                let named = value == "bool" || value.ends_with(".bool");
                let code = value.contains('=')
                    && value
                        .split(|c: char| !c.is_alphanumeric() && c != '_')
                        .any(|word| word == "bool");
                if named || code {
                    return false;
                }
                if at == At::Target {
                    at = At::Body;
                }
            }
            Tok::Name { .. } | Tok::Dot | Tok::Async => {}
            _ if at == At::Target => at = At::Body,
            _ => {}
        }
    }
    true
}

/// The old and the new chain and the one operand the edit touches; None
/// when the lines differ in any other way.
fn edited_operand(
    old_line: &str,
    new_line: &str,
    bool_is_builtin: impl Fn() -> bool,
) -> Option<Edit> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let old_tokens = spellings(old_line)?;
    let new_tokens = spellings(new_line)?;
    if old_tokens.first().map(|(tok, _)| tok) != new_tokens.first().map(|(tok, _)| tok) {
        return None;
    }
    let (old_returns, old_body) = statement_body(&old_tokens)?;
    let (new_returns, new_body) = statement_body(&new_tokens)?;
    // `bool(a or b)` holds the chain `a or b`. The two lines must be wrapped
    // alike: an edit of the wrapper itself is not an edit of one operand.
    let (old_wrappers, old_inner) = unwrapped(old_body);
    let (new_wrappers, new_inner) = unwrapped(new_body);
    let wrapped_alike = old_wrappers == new_wrappers
        && (!new_wrappers.contains(&Wrapper::Bool) || bool_is_builtin());
    let wrapped = wrapped_alike && !new_wrappers.is_empty();
    let truth_only = wrapped_alike
        && new_wrappers
            .iter()
            .any(|wrapper| *wrapper != Wrapper::Group);
    let (old_body, new_body) = if wrapped_alike {
        (old_inner, new_inner)
    } else {
        (old_body, new_body)
    };
    let old = chain(old_returns, old_body)?;
    let new = chain(new_returns, new_body)?;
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
            truth_only,
            wrapped,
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
        truth_only,
        wrapped,
    })
}

/// The expression tokens of a `return`, `if`, `elif` or `while` line, and
/// whether the statement is a `return`.
fn statement_body(tokens: &[Token]) -> Option<(bool, &[Token])> {
    match tokens.split_first()? {
        ((Tok::Return, _), rest) => Some((true, rest)),
        ((Tok::If | Tok::Elif | Tok::While, _), rest) => match rest.split_last()? {
            ((Tok::Colon, _), body) => Some((false, body)),
            _ => None,
        },
        _ => None,
    }
}

/// The wrappers around the whole expression, outermost first, and the
/// expression inside them.
fn unwrapped(body: &[Token]) -> (Vec<Wrapper>, &[Token]) {
    let plain = (Vec::new(), body);
    let (wrapper, (mut wrappers, inner)) = match body {
        // `not` holds the chain only when what follows is one whole wrapper:
        // `not (a) or b` negates `a` alone.
        [(Tok::Not, _), rest @ ..] => match unwrapped(rest) {
            (wrappers, _) if wrappers.is_empty() => return plain,
            inside => (Wrapper::Not, inside),
        },
        [(Tok::Name { name }, _), rest @ ..] if name == "bool" => match whole_group(rest) {
            Some(inner) => (Wrapper::Bool, unwrapped(inner)),
            None => return plain,
        },
        _ => match whole_group(body) {
            Some(inner) => (Wrapper::Group, unwrapped(inner)),
            None => return plain,
        },
    };
    wrappers.insert(0, wrapper);
    (wrappers, inner)
}

/// The tokens inside the parenthesis that opens `tokens`, when it closes at
/// their end (`(a or b)`, and not `(a) or (b)`).
fn whole_group(tokens: &[Token]) -> Option<&[Token]> {
    if !matches!(tokens.first(), Some((Tok::Lpar, _))) {
        return None;
    }
    let mut depth = 0usize;
    for (index, (tok, _)) in tokens.iter().enumerate() {
        match tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (index + 1 == tokens.len()).then(|| tokens.get(1..index))?;
                }
            }
            _ => {}
        }
    }
    None
}

/// An expression as a chain of operands joined by one top-level connective;
/// an expression with no connective is a chain of one.
fn chain(returns: bool, body: &[Token]) -> Option<Chain> {
    let mut depth = 0usize;
    let mut connective = None;
    let mut operands = vec![Vec::new()];
    for token in body {
        match &token.0 {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.checked_sub(1)?,
            // A conditional expression, lambda, tuple, generator or walrus at
            // the top level is not a plain chain.
            Tok::For
            | Tok::If
            | Tok::Else
            | Tok::Lambda
            | Tok::Comma
            | Tok::ColonEqual
            | Tok::Colon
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

#[cfg(test)]
mod bool_reading_tests {
    use super::bool_is_builtin;

    #[test]
    fn a_bool_that_is_only_read_or_annotates_is_the_builtin() {
        for source in [
            "def f(x) -> bool:\n    return bool(x)\n",
            "def f(\n    x: bool = False,\n    *,\n    y: list[bool],\n) -> None:\n    pass\n",
            "async def f(x: int) -> dict[str, bool]:\n    return not bool(x)\n",
            "def f(x: \"bool | None\" = None) -> \"bool\":\n    return x\n",
            "class K:\n    flag: bool\n    kind: type = bool\n    self.other: bool = bool(1)\n",
            "def f(x):\n    \"\"\"Say so.\n\n    Returns:\n        bool: True if x == 1.\n    \"\"\"\n",
            "from typing import Any  # bool: see below\n",
            "def f(x, kind=bool):\n    return isinstance(x, (bool, int))\n",
            "KINDS = (bool, int)\nNAMES: dict = {bool: \"b\"}\n",
            "x = 1; y: bool = True\n",
            "msg = f\"cannot convert to bool: {x!r}\"\n",
        ] {
            assert!(bool_is_builtin(source), "{source}");
        }
    }

    #[test]
    fn a_bool_that_may_be_rebound_is_not() {
        for source in [
            "bool = str\n",
            "bool: type = str\n",
            "flag = bool = str\n",
            "flag, bool = 1, str\n",
            "(\n    flag,\n    bool,\n) = 1, str\n",
            "def f(bool):\n    pass\n",
            "def f(x, bool: type = str):\n    pass\n",
            "def f(x=lambda bool: 1):\n    pass\n",
            "def f(x: (bool := str)) -> bool:\n    return x\n",
            "def f() -> bool: bool = 1\n",
            "def bool(x) -> bool:\n    return x\n",
            "class bool:\n    pass\n",
            "for (flag, bool) in pairs():\n    pass\n",
            "with opened((1, 2)) as (flag, bool):\n    pass\n",
            "if x: from copy import copy as bool\n",
            "from tools import *\n",
            "from tools import bool\n",
            "match x:\n    case [bool]:\n        pass\n",
            "match x:\n    case Flag(bool):\n        pass\n",
            "globals()[\"bool\"] = str\n",
            "globals().update(bool=str)\n",
            "setattr(builtins, \"bool\", str)\n",
            "builtins.bool = str\n",
            "msg = f\"{(bool := 1)}\"\n",
            "exec(\"bool = str\")\n",
            "def f(:\n",
        ] {
            assert!(!bool_is_builtin(source), "{source}");
        }
    }
}
