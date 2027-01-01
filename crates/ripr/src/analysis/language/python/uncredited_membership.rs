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
//! call of the owner: a spelling the test's own imports resolve to it, which
//! includes an alias (`from pkg.keys import typedkey as key`), or its plain
//! name, bare (`typedkey(..)`) or through a module path (`keys.typedkey(..)`).
//! A same-named function the test imports from somewhere else
//! (`other.typedkey(..)`) is not the owner. The read is used only to withhold a
//! repair; it never credits `exposed`.

use super::admission::dotted_name;
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::{PythonOwner, PythonTest};
use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
use crate::domain::{OracleStrength, OwnerKind};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};

/// The uncredited membership assertions whose member operand calls `owner`,
/// the first of each test, with their test.
pub(super) fn uncredited_membership_assertions<'a, 'b>(
    owner: &'a PythonOwner,
    related_candidates: &'a [PythonRelatedCandidate<'b>],
) -> impl Iterator<Item = (&'a PythonRelatedCandidate<'b>, String)> {
    let reads = owner.owner_kind == Some(OwnerKind::Function) && !owner.name.is_empty();
    related_candidates
        .iter()
        .filter(move |candidate| {
            reads && candidate.relation.uses_oracle() && candidate.forwarder.is_none()
        })
        .filter_map(|candidate| {
            let test = candidate.test;
            test.assertions.iter().find_map(|assertion| {
                // `in`, `assertIn` and `assertNotIn` all spell one of these;
                // skip the parse for every other weak assertion.
                if assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    || !(assertion.text.contains("in") || assertion.text.contains("In"))
                {
                    return None;
                }
                let (callee, unittest) = membership_member_callee(&assertion.text)?;
                if !names_owner(&callee, owner, test) {
                    return None;
                }
                // A replaced `assertIn` may pass on any value (#17880).
                if unittest && !assertion.stock_unittest_receiver {
                    return None;
                }
                Some((candidate, assertion.text.trim().to_string()))
            })
        })
}

/// Whether `callee`, as `test` spells it, calls `owner`. The test's imports
/// decide when they reach the owner's module; a plain match on the owner's name
/// still counts otherwise (a star import, a function-local import), because
/// this read only withholds a card.
fn names_owner(callee: &str, owner: &PythonOwner, test: &PythonTest) -> bool {
    let callees = owner_module_callees(test, owner);
    if callees.iter().any(|spelling| spelling == callee) {
        return true;
    }
    let root = |path: &str| path.split('.').next().unwrap_or_default().to_string();
    let by_name = callee.rsplit('.').next() == Some(owner.name.as_str())
        // A method on the test case is never the module function.
        && root(callee) != "self";
    // The test reaches the owner through one import and this callee through
    // another, so the shared last name is a coincidence.
    let imported_elsewhere = !callees.is_empty()
        && test
            .imports
            .iter()
            .any(|import| root(&import.alias) == root(callee));
    by_name && !imported_elsewhere
}

/// The dotted callee of the member operand when `assertion_text` is a
/// membership assertion whose member is a call, and whether it is a
/// `self.assertIn` / `self.assertNotIn` form.
fn membership_member_callee(assertion_text: &str) -> Option<(String, bool)> {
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
    Some((dotted_name(call.func.as_ref())?, unittest))
}

#[cfg(test)]
mod tests;
