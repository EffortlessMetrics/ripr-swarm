//! An uncredited membership assertion on the changed owner's result (#17435).
//!
//! `self.assertNotIn(keys.typedkey(1.0), cache)` or `assert typedkey(1.0) not
//! in cache` tests the owner's returned value against a collection. Static
//! evidence grades that as a relational check, not an exact pin, and keeping
//! it uncredited is honest. Routing a ready repair card to "strengthen" that
//! same test is not: the membership test compares the whole returned value
//! (by hash and equality for a dict or set), so it may already fail on the
//! edit, and the card would send the user to rewrite a test that already
//! notices the change.
//!
//! The forms read are unittest `self.assertIn(member, container)` and
//! `self.assertNotIn(member, container)` (only where the class keeps
//! unittest's own assert), and a pytest `assert member in container` or
//! `assert member not in container`. The member operand must itself be a
//! call of the owner by name, bare (`typedkey(..)`) or through a module path
//! (`keys.typedkey(..)`). The read is used only to withhold a repair; it never
//! credits `exposed`.

use super::PythonOwner;
use super::related_tests::PythonRelatedCandidate;
use crate::domain::{OracleStrength, OwnerKind};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use rustpython_parser::{Mode, parse};

/// The first uncredited membership assertion whose member operand calls
/// `owner`, as `(test name, assertion text)`.
pub(super) fn uncredited_membership_assertion(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<(String, String)> {
    if owner.owner_kind != Some(OwnerKind::Function) || owner.name.is_empty() {
        return None;
    }
    related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle() && candidate.forwarder.is_none())
        .find_map(|candidate| {
            candidate.test.assertions.iter().find_map(|assertion| {
                if assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    || !assertion.text.contains(owner.name.as_str())
                {
                    return None;
                }
                let unittest = membership_member_calls_owner(&assertion.text, &owner.name)?;
                // A replaced `assertIn` may pass on any value (#17880).
                if unittest && !assertion.stock_unittest_receiver {
                    return None;
                }
                Some((
                    candidate.test.name.clone(),
                    assertion.text.trim().to_string(),
                ))
            })
        })
}

/// `Some(unittest)` when `assertion_text` is a membership assertion whose
/// member operand is a call of `owner_name`; `unittest` says whether it is a
/// `self.assertIn` / `self.assertNotIn` form.
pub(super) fn membership_member_calls_owner(
    assertion_text: &str,
    owner_name: &str,
) -> Option<bool> {
    let text = assertion_text.trim();
    let Ok(Mod::Module(module)) = parse(text, Mode::Module, "<assertion>") else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let (member, unittest) = match statement {
        Stmt::Assert(assert) => {
            let Expr::Compare(compare) = assert.test.as_ref() else {
                return None;
            };
            let ([ast::CmpOp::In | ast::CmpOp::NotIn], [_container]) =
                (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            (compare.left.as_ref(), false)
        }
        Stmt::Expr(expression) => {
            let Expr::Call(call) = expression.value.as_ref() else {
                return None;
            };
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            if !matches!(attribute.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
                || !matches!(attribute.attr.as_str(), "assertIn" | "assertNotIn")
            {
                return None;
            }
            let [member, _container, ..] = call.args.as_slice() else {
                return None;
            };
            (member, true)
        }
        _ => return None,
    };
    let Expr::Call(call) = member else {
        return None;
    };
    let names_owner = match call.func.as_ref() {
        Expr::Name(callee) => callee.id.as_str() == owner_name,
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == owner_name && module_path(attribute.value.as_ref())
        }
        _ => false,
    };
    names_owner.then_some(unittest)
}

/// A dotted name path (`keys`, `pkg.keys`): a module reference, never a call
/// result or a `self` receiver.
fn module_path(expr: &Expr) -> bool {
    match expr {
        Expr::Name(name) => name.id.as_str() != "self",
        Expr::Attribute(attribute) => module_path(attribute.value.as_ref()),
        _ => false,
    }
}
