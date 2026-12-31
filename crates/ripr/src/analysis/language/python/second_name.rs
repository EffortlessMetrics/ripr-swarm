//! A method its class body binds to a second name (#23462).
//!
//! ```python
//! class Bag:
//!     def keep(self, other): ...
//!     __iand__ = keep
//! ```
//!
//! `bag &= [2]` and `bag.also([2])` run `keep` without spelling it, so "no test
//! reaches `keep`" is not a safe claim where a test of the class uses such a
//! name. The answer is a static limit. It relates no test and credits nothing.

use super::related_tests::{
    PythonRelatedCandidate, dunder_protocol_use, is_dunder_name, test_references_owner_class,
};
use super::static_limits::PythonStaticLimit;
use super::{PythonOwner, PythonTest};
use crate::domain::StaticLimitKind;
use rustpython_parser::ast::{Expr, Stmt};

const EVIDENCE_MARKER: &str = "a second name of the same method";

/// The other names `method` gets by plain assignments of its class body, in
/// source order.
pub(super) fn second_names(class_body: &[Stmt], method: &str) -> Vec<String> {
    let mut names = Vec::new();
    for statement in class_body {
        let Stmt::Assign(assign) = statement else {
            continue;
        };
        if !matches!(assign.value.as_ref(), Expr::Name(value) if value.id.as_str() == method) {
            continue;
        }
        for target in &assign.targets {
            if let Expr::Name(name) = target
                && name.id.as_str() != method
                && !names.iter().any(|known| known == name.id.as_str())
            {
                names.push(name.id.to_string());
            }
        }
    }
    names
}

/// The limit of a method with no related test, when a test that names the
/// class uses one of the method's other names.
pub(super) fn second_name_limit(
    owner: &PythonOwner,
    all_tests: &[PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let names = &owner.class_facts.second_names;
    if names.is_empty() || owner.class_path.is_empty() || !related_candidates.is_empty() {
        return None;
    }
    let class = owner.class_path.as_str();
    let name = all_tests
        .iter()
        .filter(|test| test_references_owner_class(test, owner, class))
        .find_map(|test| names.iter().find(|name| uses(&test.body_text, name)))?;
    let method = &owner.qualified_name;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: format!(
            "static_limit dynamic_dispatch: `{name}` is {EVIDENCE_MARKER}, `{method}`"
        ),
        missing: format!(
            "Static limit `dynamic_dispatch`: `{class}` also binds `{method}` to `{name}`, and a test that names `{class}` uses that name; ripr does not follow it to the method, so it does not claim that no test reaches it."
        ),
    })
}

pub(super) fn is_second_name_limit(limit: &PythonStaticLimit) -> bool {
    limit.evidence.contains(EVIDENCE_MARKER)
}

/// Whether `body` uses `name`: as an attribute, or through the syntax that runs
/// a method of that name.
fn uses(body: &str, name: &str) -> bool {
    let dotted = format!(".{name}");
    body.match_indices(&dotted).any(|(at, _)| {
        !body[at + dotted.len()..].starts_with(|ch: char| ch == '_' || ch.is_alphanumeric())
    }) || (is_dunder_name(name)
        && dunder_protocol_use(body, name)
            .unwrap_or_else(|| operator(name).is_none_or(|symbol| body.contains(&symbol))))
}

/// The operator that runs the dunder `name`. None for a dunder that runs
/// without one (`__call__`, `__repr__`).
fn operator(name: &str) -> Option<String> {
    let word = name.trim_matches('_');
    let plain = |word: &str| {
        Some(match word {
            "and" => "&",
            "or" => "|",
            "xor" => "^",
            "add" | "pos" => "+",
            "sub" | "neg" => "-",
            "mul" => "*",
            "truediv" => "/",
            "floordiv" => "//",
            "mod" => "%",
            "pow" => "**",
            "matmul" => "@",
            "lshift" => "<<",
            "rshift" => ">>",
            "lt" => "<",
            "gt" => ">",
            "le" => "<=",
            "ge" => ">=",
            "invert" => "~",
            _ => return None,
        })
    };
    if let Some(symbol) = plain(word) {
        return Some(symbol.to_string());
    }
    if let Some(symbol) = word.strip_prefix('i').and_then(plain) {
        // Without `__iand__`, `a &= b` runs `__and__`; the reverse never holds.
        return Some(format!("{symbol}="));
    }
    word.strip_prefix('r').and_then(plain).map(str::to_string)
}

#[cfg(test)]
mod tests;
