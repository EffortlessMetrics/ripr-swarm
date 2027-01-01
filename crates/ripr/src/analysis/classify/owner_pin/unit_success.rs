//! #22844: a test that a check function succeeds.
//!
//! `fn check(name: &str) -> Result<(), E>` ends in `Ok(())`, which holds no
//! value beside the success itself. Where that line is the owner's only
//! success, `assert!(check("abc").is_ok())` and `check("abc").unwrap();` pass
//! exactly when `assert_eq!(check("abc"), Ok(()))` does, so they read as that
//! comparison and take every gate it takes.
//!
//! There are only two outcomes, so an old version often succeeded at the
//! test's input too (`save(x)` to `save(x)?; Ok(())`). The reading needs an
//! owner the diff adds, or one whose only change is this line and an old line
//! that was the error.

use super::{
    is_plain_or_std_macro, matches_pin_condition, outer_assertion_condition,
    source_binds_value_name, unwrapped_call,
};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_expression;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};
use std::path::Path;

/// The unit success an owner's changed exit returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) enum UnitSuccess {
    /// `Ok(())`.
    Ok,
    /// `Some(())`.
    Some,
}

/// A returned line without its `return` and `;`.
fn returned(line: &str) -> &str {
    let line = line.trim();
    let line = line.strip_suffix(';').unwrap_or(line).trim_end();
    line.strip_prefix("return ").unwrap_or(line).trim()
}

/// `name` and the one argument of `name(argument)`.
fn constructor(text: &str) -> Option<(String, ast::Expr)> {
    let ast::Expr::CallExpr(call) = parse_clean_expression(text)? else {
        return None;
    };
    let mut arguments = call.arg_list()?.args();
    let argument = arguments.next()?;
    arguments
        .next()
        .is_none()
        .then_some((call.expr()?.syntax().text().to_string(), argument))
}

impl UnitSuccess {
    /// The unit success a returned-value `probe` changes its line to.
    pub(in crate::analysis::classify) fn read(probe: &Probe) -> Option<Self> {
        if !matches!(probe.family, ProbeFamily::ReturnValue) {
            return None;
        }
        let (name, value) = constructor(returned(&probe.expression))?;
        if !matches!(&value, ast::Expr::TupleExpr(tuple) if tuple.fields().next().is_none()) {
            return None;
        }
        match name.as_str() {
            "Ok" => Some(Self::Ok),
            "Some" => Some(Self::Some),
            _ => None,
        }
    }

    /// The next step for a success no assertion is known to require. An exact
    /// value cannot be asked for: `()` has only one.
    pub(in crate::analysis::classify) fn next_step(self) -> &'static str {
        match self {
            Self::Ok => {
                "`Ok(())` holds no value to compare. Check whether an existing test requires a call that reaches this line to succeed, with `.unwrap()` or `assert!(..is_ok())`. Add such a test only if none does."
            }
            Self::Some => {
                "`Some(())` holds no value to compare. Check whether an existing test requires a call that reaches this line to return `Some`, with `.unwrap()` or `assert!(..is_some())`. Add such a test only if none does."
            }
        }
    }

    /// Whether the line this success replaces returned the failure.
    pub(super) fn replaces_the_failure(self, old_line: &str) -> bool {
        let old = returned(old_line);
        match self {
            Self::Ok => constructor(old).is_some_and(|(name, _)| name == "Err"),
            Self::Some => old == "None",
        }
    }

    /// The comparison operand this success is.
    pub(super) fn expected(self) -> &'static str {
        match self {
            Self::Ok => "Ok(())",
            Self::Some => "Some(())",
        }
    }

    /// Whether the owner's file leaves the constructors their std meaning.
    pub(super) fn has_std_constructors(self, owner_file: &Path, index: &RustIndex) -> bool {
        let names = match self {
            Self::Ok => ["Ok", "Err"],
            Self::Some => ["Some", "None"],
        };
        index.files().get(owner_file).is_some_and(|facts| {
            names
                .into_iter()
                .all(|name| !source_binds_value_name(&facts.source, name))
        })
    }

    /// The operand `assertion` requires to be this success.
    pub(super) fn operand(self, assertion: &str) -> Option<String> {
        let statement = assertion.trim();
        if let Some(call) = unwrapped_call(statement.strip_suffix(';').unwrap_or(statement)) {
            let expression = parse_clean_expression(call)?;
            return matches!(
                expression,
                ast::Expr::CallExpr(_)
                    | ast::Expr::MethodCallExpr(_)
                    | ast::Expr::AwaitExpr(_)
                    | ast::Expr::PathExpr(_)
            )
            .then(|| call.to_string());
        }
        if let Some(condition) = matches_pin_condition(statement) {
            return self.matched_operand(&condition);
        }
        if !is_plain_or_std_macro(statement, "assert") {
            return None;
        }
        let condition = parse_clean_expression(outer_assertion_condition(statement)?.trim())?;
        let (negated, check) = match condition {
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
                (true, prefix.expr()?)
            }
            other => (false, other),
        };
        let ast::Expr::MethodCallExpr(check) = check else {
            return None;
        };
        if check.arg_list()?.args().next().is_some() {
            return None;
        }
        let succeeds = match self {
            Self::Ok => ["is_ok", "is_err"],
            Self::Some => ["is_some", "is_none"],
        }[usize::from(negated)];
        (check.name_ref()?.text() == succeeds)
            .then(|| {
                check
                    .receiver()
                    .map(|call| call.syntax().text().to_string())
            })
            .flatten()
    }

    /// `check(..)` of `matches!(check(..), Ok(()))` or `Ok(_)`.
    fn matched_operand(self, condition: &str) -> Option<String> {
        let inner = condition
            .trim()
            .strip_prefix("matches!")?
            .trim()
            .strip_prefix('(')?
            .strip_suffix(')')?;
        let (operand, pattern) = inner.trim_end().trim_end_matches(',').rsplit_once(',')?;
        let spelled: String = pattern.split_whitespace().collect();
        let accepted = match self {
            Self::Ok => ["Ok(())", "Ok(_)"],
            Self::Some => ["Some(())", "Some(_)"],
        };
        accepted
            .contains(&spelled.as_str())
            .then(|| operand.trim().to_string())
    }
}
