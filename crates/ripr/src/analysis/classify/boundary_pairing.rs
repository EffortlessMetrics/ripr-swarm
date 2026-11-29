//! Same-test pairing for boundary-class (predicate) probes.
//!
//! `exposed` requires one test that both feeds a boundary input to the owner
//! and holds a discriminating oracle on that call's result. Crediting a
//! boundary call from one test and an exact oracle from another is a false
//! `exposed` (#4828): `>=` → `>` still passes both tests.

use super::super::facts::{CallFact, FunctionContainer};
use super::super::rust_index::{
    FunctionSummary, OracleFact, RustIndex, TestSummary, extract_literals,
};
use super::activation::{
    boundary_parameter_field_projection, call_arguments, comparison_operands, function_parameters,
    owner_argument_values,
};
use super::helper_transfer::{HelperChain, asserting_method_entry, chain_forwards_owner_result};
use super::owner_pin::closure_adaptor::{
    AdaptorTail, admitted_owner_adaptor_tail, argument_sequences, owner_adaptor_tail,
};
use super::reveal::assertion_comparison_operands;
use super::slice_boundary::literal_slice_length;
use super::text::delimited_contents_at;
use crate::analysis::syntax::HelperLoan;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;
#[cfg(test)]
use crate::value_origins::LocatedValueFact as ValueFact;
use ra_ap_syntax::ast::{HasArgList, HasName};
use ra_ap_syntax::{AstNode, ast};

mod borrowed_result;
mod bound_result;

/// A whole returned comparison with a sibling gate needs an observed call on
/// which the old and new Boolean results differ. Read both results from the
/// same asserted operands so another call cannot lend its input or oracle.
pub(in crate::analysis) fn unpaired_return_gate(
    probe: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    index: &RustIndex,
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<String> {
    use super::owner_pin::short_circuit::ShortCircuitTail;
    if probe.family != ProbeFamily::ReturnValue
        || !(probe.expression.contains("&&") || probe.expression.contains("||"))
    {
        return None;
    }
    let after = ShortCircuitTail::parse(&owner.body, &probe.expression)?;
    let before = after.with_chain(probe.before.as_deref()?)?;
    let change = after.comparison_gate(&before)?;
    let paired = tests.iter().any(|test| {
        test.assertions.iter().any(|assertion| {
            if !(test.start_line..=test.end_line).contains(&assertion.line)
                || !admitted(test, assertion)
                || !super::call_identity::boundary_owner_calls_resolve(
                    index,
                    owner,
                    test,
                    &assertion.text,
                    assertion.line,
                )
            {
                return false;
            }
            let bare = assertion_comparison_operands(&assertion.text).is_none();
            asserted_result_operands(test, &assertion.text, owner)
                .iter()
                .any(|operand| {
                    let bound = super::owner_pin::let_bound_owner_call(
                        test,
                        assertion,
                        operand,
                        "",
                        &owner.name,
                        super::owner_pin::LetObservation::Scalar,
                        bare,
                    );
                    let (call, line) = match bound {
                        Some(call) => {
                            // The initializer is a borrowed slice of this test's body.
                            let offset = call.as_ptr() as usize - test.body.as_ptr() as usize;
                            let line = test.start_line
                                + test.body[..offset]
                                    .bytes()
                                    .filter(|ch| *ch == b'\n')
                                    .count();
                            (call, line)
                        }
                        None => (operand.as_str(), assertion.line),
                    };
                    super::owner_pin::is_whole_free_owner_call(call, &owner.name)
                        && super::call_identity::boundary_owner_calls_resolve(
                            index, owner, test, call, line,
                        )
                        && call_arguments(call, &owner.name)
                            .is_some_and(|args| change.witnessed_by(test, &args, line, &owner.name))
                })
        })
    });
    (!paired).then(|| format!("Propagation unknown: no observed call establishes a changed return through the Boolean gate `{}`", change.gate_name))
}

/// Token carried in the discriminate summary when a predicate would otherwise
/// read `exposed` without an admitted oracle on the boundary call.
pub(in crate::analysis) const SAME_TEST_PAIRING_MISSING: &str = "same_test_pairing_missing";

/// A whole returned comparison has the same boundary-observation obligation
/// as its predicate companion. This is an activation/pairing view only: it
/// never emits a second finding or supplies an assertion's sink identity.
pub(in crate::analysis) fn returned_boundary_probe(
    probe: &Probe,
    owner: &FunctionSummary,
    index: &RustIndex,
    unconditional_boolean: bool,
) -> Option<Probe> {
    if !matches!(probe.family, ProbeFamily::ReturnValue) {
        return None;
    }
    let expression = if unconditional_boolean {
        probe.expression.clone()
    } else {
        admitted_owner_adaptor_tail(owner, index)
            .filter(|tail| tail.tail_is(&probe.expression))?
            .closure_body
    };
    let source = format!("fn __returned_boundary() {{ {expression} }}");
    let parsed = crate::analysis::syntax::parse_clean_source_file(&source)?;
    let function = parsed.tree().syntax().children().find_map(ast::Fn::cast)?;
    let statements = function.body()?.stmt_list()?;
    let mut value = statements.tail_expr().or_else(|| {
        let mut statements = statements.statements();
        let ast::Stmt::ExprStmt(statement) = statements.next()? else {
            return None;
        };
        statements
            .next()
            .is_none()
            .then(|| statement.expr())
            .flatten()
    })?;
    for _ in 0..16 {
        value = match value {
            ast::Expr::ParenExpr(paren) => paren.expr()?,
            ast::Expr::ReturnExpr(returned) => returned.expr()?,
            other => {
                let ast::Expr::BinExpr(comparison) = other else {
                    return None;
                };
                if !matches!(comparison.op_kind(), Some(ast::BinaryOp::CmpOp(_))) {
                    return None;
                }
                let mut predicate = probe.clone();
                predicate.family = ProbeFamily::Predicate;
                predicate.delta = DeltaKind::Control;
                predicate.expression = comparison.syntax().text().to_string();
                return Some(predicate);
            }
        };
    }
    None
}

pub(in crate::analysis) fn same_test_pairing_missing_summary() -> String {
    format!(
        "Check unconfirmed: no supported assertion that distinguishes the changed behavior is paired with the owner's boundary call ({SAME_TEST_PAIRING_MISSING}); a boundary input and a separate exact assertion do not establish that pairing"
    )
}

/// Activation recomputed from one test alone.
pub(in crate::analysis) type TestActivation<'a> = &'a dyn Fn(&TestSummary) -> ActivationEvidence;

/// Pair only a forwarding wrapper entry, without admitting direct owner or
/// bound-local paths when the aggregate owner identity is unresolved.
pub(in crate::analysis) fn has_wrapper_boundary_oracle_pairing(
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    entry: WrapperEntryPairing<'_>,
    assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    index: &RustIndex,
) -> bool {
    let Some(hop) = entry.chain.hops.last() else {
        return false;
    };
    tests.iter().any(|test| {
        let scope = super::argument_fold::FoldScope::of_test(test, index);
        let rows = std::cell::OnceCell::new();
        test.assertions.iter().any(|assertion| {
            (test.start_line..=test.end_line).contains(&assertion.line)
                && assertion_admitted(test, assertion)
                && assertion_is_discriminating(assertion)
                && ((chain_forwards_owner_result(&owner.name, entry.chain)
                    && ((entry.entry_admitted)(test, assertion)
                        || mapped_literal_entry_admitted(owner, entry.chain, assertion)))
                    || mapped_enum_entry_admitted(owner, entry.chain, test, assertion, index))
                && assertion_names_one_entry_call(
                    owner,
                    &hop.caller.name,
                    assertion,
                    Some((test, scope)),
                )
                && assertion_observes_boundary_entry_call(
                    owner,
                    &hop.caller.name,
                    assertion,
                    rows.get_or_init(|| (entry.test_activation)(test)),
                )
        })
    })
}

/// The helper chain a wrapper-entry pin pairs through (#6694 / #6672), and
/// activation recomputed from one test alone. The entry path reads only those
/// per-test rows (#6780 review): `ValueFact` carries no source test, so a row
/// from the run-wide activation cannot be told apart from a same-line row of
/// another test in another file.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct WrapperEntryPairing<'a> {
    pub(in crate::analysis) chain: &'a HelperChain,
    pub(in crate::analysis) test_activation: TestActivation<'a>,
    /// Independently establish the entry result and expected operand.
    pub(in crate::analysis) entry_admitted: &'a dyn Fn(&TestSummary, &OracleFact) -> bool,
    /// The check helper an admitted assertion is borrowed from, without the
    /// owner-call identity gate of `helper_loan`: a method-hop chain's
    /// asserting entry (#9329) reaches the owner through the method, so the
    /// helper never names the owner. See [`entry_loan_pairs_boundary_call`].
    pub(in crate::analysis) entry_loan: &'a dyn Fn(&TestSummary, &OracleFact) -> Option<HelperLoan>,
}

/// #9849: confirmation for the return-value twin of a whole boolean tail.
/// The caller establishes that owner shape and assertion execution. Keep the
/// legacy predicate's broader subject matcher out of this new credit path:
/// the wrapper call must be one whole compared operand, and the expectation
/// an independent numeric or boolean literal. In particular `entry(10) * 0`
/// and a name bound from `entry(10)` do not observe the helper's result.
pub(in crate::analysis) fn wrapper_return_boundary_pinned(
    owner: &FunctionSummary,
    assertion: &OracleFact,
    chain: &HelperChain,
    activation: &ActivationEvidence,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    let Some(hop) = chain.hops.last() else {
        return false;
    };
    let name = hop.caller.name.as_str();
    let qualified = super::helper_transfer::assertion_bound_qualified_entry_path(
        index,
        test,
        assertion,
        &hop.caller,
    );
    let path = qualified.as_deref().unwrap_or(name);
    let literal = |text: &str| {
        matches!(text.trim(), "true" | "false") || argument_is_whole_numeric_literal(text.trim())
    };
    // #13625: the entry may be spelled through a module path
    // (`krate::inner::entry(10)`) exactly as through a bare import. A path
    // spelling counts only when the shared call-identity authority settles
    // that spelled path on this wrapper; a path that names another module's
    // same-named function stays refused. Only a free wrapper qualifies:
    // `qualified_owner_calls_resolve` admits every spelling of a non-free
    // owner, so a method wrapper must not borrow a path-spelled `X::name(..)`.
    let free_wrapper = hop.caller.item.container == FunctionContainer::Free;
    let whole_entry = |subject: &str| {
        if qualified.is_some() {
            return super::helper_transfer::operand_is_exact_call(subject, path);
        }
        super::owner_pin::direct_call_name(subject) == Some(name)
            || (free_wrapper
                && path_qualified_whole_call(subject, name).is_some()
                && super::call_identity::qualified_owner_calls_resolve(
                    index,
                    &hop.caller,
                    test,
                    subject,
                    assertion.line,
                ))
    };
    let whole_call = assertion_comparison_operands(&assertion.text).is_some_and(|[left, right]| {
        (whole_entry(left) && literal(right)) || (whole_entry(right) && literal(left))
    });
    assertion.text.trim_start().starts_with("assert_eq!")
        && assertion.kind == OracleKind::ExactValue
        && assertion.strength == OracleStrength::Strong
        && whole_call
        && chain_forwards_owner_result(&owner.name, chain)
        && assertion_names_one_entry_call_at_path(owner, name, path, assertion, Some((test, scope)))
        && assertion_observes_boundary_entry_call(owner, name, assertion, activation)
}

/// True when some related test both feeds a boundary input to the owner and
/// holds an admitted discriminating oracle on that call's result.
///
/// Boundary credit is the activation authority's `==` facts (named constants,
/// helper hops, local bindings), not a second matcher. Call-argument matching
/// remains only for the literal/parameter shape those facts do not cover: the
/// argument must *be* the boundary literal or a name bound to it. An expression
/// that merely mentions the literal (`if false { 10 } else { 50 }`,
/// `std::cmp::max(10, 50)`) does not pair (#6668).
///
/// Non-predicate probes are not this gate; the caller must not use a `true`
/// result to promote a family this function does not judge.
///
/// `owner_pinned` is reveal's owner-return pin (RIPR-SPEC-0197): an
/// `assert!(owner(x))` on a bool owner discriminates its whole result even
/// though the classifier reads a bare `assert!` as a weak relational check.
///
/// `helper_loan` is the owner-pin admission's check helper an admitted
/// assertion is borrowed from (#6482). Such an assertion pairs through the
/// helper's calls in the test: see [`loan_pairs_boundary_call`].
///
/// `wrapper_entry` carries the RIPR-SPEC-0159 chain when the owner is a
/// helper reached through a wrapper; see [`WrapperEntryPairing`].
#[allow(
    clippy::too_many_arguments,
    reason = "boundary pairing's admission callbacks plus the optional wrapper entry and #6482 helper loan"
)]
pub(in crate::analysis) fn has_same_test_boundary_oracle_pairing(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    activation: &ActivationEvidence,
    assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    owner_pinned: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    helper_loan: &dyn Fn(&TestSummary, &OracleFact) -> Option<HelperLoan>,
    wrapper_entry: Option<WrapperEntryPairing<'_>>,
    index: &RustIndex,
) -> bool {
    if !matches!(probe.family, ProbeFamily::Predicate) {
        return false;
    }
    let Some(owner) = owner_fn else {
        return false;
    };
    // RIPR-SPEC-0265: a changed closure body of an adaptor tail pairs only
    // through the element path, which requires the compared operand to be
    // one whole owner call. Activation's element facts (`x == 0` on a call
    // line) must never make a call, a bound local or a helper call a
    // boundary one: `let r = pos(xs); assert_eq!(r[1], ..)` observes a
    // projection that may not tell `>` from `>=`. A tail rules 1 and 2 may
    // not read (a `collect` into a rebound `Vec`) pairs nothing. Computed
    // once for every related test.
    if owner_adaptor_tail(owner).is_some_and(|tail| tail.closure_body_is(&probe.expression)) {
        let Some(element) = admitted_owner_adaptor_tail(owner, index)
            .and_then(|tail| adaptor_element_boundary(probe, tail))
        else {
            return false;
        };
        return related_tests.iter().any(|test| {
            test_pairs_boundary_element(
                owner,
                test,
                &element,
                assertion_admitted,
                owner_pinned,
                helper_loan,
                index,
            )
        });
    }
    if wrapper_entry.is_some_and(|entry| {
        let Some(hop) = entry.chain.hops.last() else {
            return false;
        };
        related_tests.iter().any(|test| {
            let rows = std::cell::OnceCell::new();
            let method_identity = std::cell::OnceCell::new();
            test.assertions.iter().any(|assertion| {
                assertion_admitted(test, assertion)
                    && ((super::helper_transfer::assertion_bound_qualified_entry_path(
                            index, test, assertion, &hop.caller,
                        ).is_some()
                        && wrapper_return_boundary_pinned(
                            owner, assertion, entry.chain,
                            rows.get_or_init(|| (entry.test_activation)(test)), test, index,
                        ))
                        // The receiver/result producer supplies identity; the
                        // existing per-test transferred equality row supplies
                        // this same assertion's boundary, independently.
                        || ((test.start_line..=test.end_line).contains(&assertion.line)
                            && assertion_is_discriminating(assertion)
                            && super::helper_transfer::method_entry_result_identity(
                                &owner.name, entry.chain,
                                &[(test, RelationReason::HelperOwnerCall)], index,
                                test, assertion, &method_identity,
                            )
                            && assertion_observes_boundary_entry_call(
                                owner, &hop.caller.name, assertion,
                                rows.get_or_init(|| (entry.test_activation)(test)),
                            )))
            })
        })
    }) {
        return true;
    }
    // #6694 / #6672: a private helper reached only through a wrapper pairs
    // on the wrapper call when every hop hands the helper's result to its
    // caller's return; any other chain shape keeps the pairing missing.
    let forwarding_entry = wrapper_entry.and_then(|entry| {
        entry
            .chain
            .hops
            .last()
            .map(|hop| (hop.caller.name.as_str(), entry))
    });
    // #9329: a method-hop chain whose top hop is the check helper asserting
    // the method's result, with every hop below forwarding the owner's.
    let asserting_entry = wrapper_entry.and_then(|entry| {
        asserting_method_entry(&owner.name, &entry.chain.hops, index)
            .map(|top| (top.caller.name.as_str(), entry))
    });
    related_tests.iter().any(|test| {
        test_pairs_boundary_input_with_oracle(
            probe,
            owner,
            test,
            activation,
            forwarding_entry,
            asserting_entry,
            assertion_admitted,
            owner_pinned,
            helper_loan,
            index,
        )
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the grouped same-test pairing inputs plus the #6482 helper loan"
)]
fn test_pairs_boundary_input_with_oracle(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    activation: &ActivationEvidence,
    forwarding_entry: Option<(&str, WrapperEntryPairing<'_>)>,
    asserting_entry: Option<(&str, WrapperEntryPairing<'_>)>,
    assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    owner_pinned: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    helper_loan: &dyn Fn(&TestSummary, &OracleFact) -> Option<HelperLoan>,
    index: &RustIndex,
) -> bool {
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    let calls_resolve = |text: &str, line: usize| {
        super::call_identity::boundary_owner_calls_resolve(index, owner, test, text, line)
    };
    // Computed at most once per test, and only when the entry path is live.
    let own_rows: std::cell::OnceCell<ActivationEvidence> = std::cell::OnceCell::new();
    test.assertions.iter().any(|assertion| {
        let bound_names = boundary_bound_locals(
            probe,
            owner,
            test,
            activation,
            scope,
            &calls_resolve,
            (assertion.line, None),
        );
        if !assertion_admitted(test, assertion)
            || !(assertion_is_discriminating(assertion) || owner_pinned(test, assertion))
        {
            return false;
        }
        // Only the asserted operands observe anything: a call or binding
        // named in a message argument (`assert!(gate(50), "{got}")`) is
        // formatted, not checked, so it cannot pair with the boundary.
        // An assertion credited from a check helper (outside the test's own
        // lines) names the helper's parameters, which may share a name with
        // a test local (`let input = 10; check(50, true)`): it pairs only
        // through the owner-pin-approved loan's exact mapping (#6482).
        if !(test.start_line..=test.end_line).contains(&assertion.line) {
            return helper_loan(test, assertion).is_some_and(|loan| {
                borrowed_result::pairs(probe, owner, test, &loan, assertion, index)
                    || (super::owner_pin::helper_pins_owner_call(
                        &loan.helper,
                        &crate::analysis::extract::mask_comments_and_strings(&test.body),
                        &owner.name,
                    ) && loan_pairs_boundary_call(owner, test, &loan, &assertion.text, activation))
            }) || (assertion_is_discriminating(assertion)
                && asserting_entry.is_some_and(|(helper, entry)| {
                    (entry.entry_loan)(test, assertion).is_some_and(|loan| {
                        loan.name == helper
                            && loan.helper.contains(&assertion.text)
                            && entry_loan_pairs_boundary_call(
                                owner,
                                test,
                                &loan,
                                own_rows.get_or_init(|| (entry.test_activation)(test)),
                            )
                    })
                }));
        }
        let operands = crate::analysis::extract::assertion_oracle_text(&assertion.text)
            .unwrap_or_else(|| assertion.text.clone());
        (calls_resolve(&operands, assertion.line)
            && assertion_observes_boundary_owner_call(
                probe, owner, test, assertion, &operands, activation, index,
            ))
            || assertion_observes_bound_name(&operands, &bound_names)
            // The wrapper entry path keeps the strict discriminating-oracle
            // rule: the owner-return pin judges the owner's own call, never
            // a wrapper's.
            || (assertion_is_discriminating(assertion)
                && forwarding_entry.is_some_and(|(name, entry)| {
                    ((chain_forwards_owner_result(&owner.name, entry.chain)
                        && ((entry.entry_admitted)(test, assertion)
                            || mapped_literal_entry_admitted(owner, entry.chain, assertion)))
                        || mapped_enum_entry_admitted(owner, entry.chain, test, assertion, index))
                        && assertion_names_one_entry_call(owner, name, assertion, Some((test, scope)))
                        && assertion_observes_boundary_entry_call(
                            owner,
                            name,
                            assertion,
                            own_rows.get_or_init(|| (entry.test_activation)(test)),
                        )
                }))
    })
}

/// A one-hop, same-root enum mapping requires real call identity, unit
/// variants with derived equality, and the test's direct enum import.
fn mapped_enum_entry_admitted(
    owner: &FunctionSummary,
    chain: &HelperChain,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> bool {
    let [hop] = chain.hops.as_slice() else {
        return false;
    };
    if hop.caller.file != owner.file
        || hop.through_macro
        || hop.receiver.is_some()
        || hop.module_qualified
    {
        return false;
    }
    let Some([left, right]) = assertion_comparison_operands(&assertion.text) else {
        return false;
    };
    let expected = if super::owner_pin::direct_call_name(left) == Some(hop.caller.name.as_str()) {
        right
    } else if super::owner_pin::direct_call_name(right) == Some(hop.caller.name.as_str()) {
        left
    } else {
        return false;
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&hop.caller.body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(list) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    if list.statements().next().is_some() {
        return false;
    }
    let Some(ast::Expr::IfExpr(branch)) = list.tail_expr() else {
        return false;
    };
    let Some(condition) = branch.condition() else {
        return false;
    };
    if super::owner_pin::direct_call_name(&condition.syntax().text().to_string())
        != Some(owner.name.as_str())
    {
        return false;
    }
    let path = |block: ast::BlockExpr| {
        let list = block.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        let ast::Expr::PathExpr(path) = list.tail_expr()? else {
            return None;
        };
        Some(path.syntax().text().to_string())
    };
    let Some(a) = branch.then_branch().and_then(path) else {
        return false;
    };
    let Some(ast::ElseBranch::Block(other)) = branch.else_branch() else {
        return false;
    };
    let Some(b) = path(other) else {
        return false;
    };
    let caller = TestSummary {
        name: hop.caller.name.clone(),
        file: hop.caller.file.clone(),
        start_line: hop.caller.start_line,
        end_line: hop.caller.end_line,
        body: hop.caller.body.clone(),
        calls: hop.caller.calls.clone(),
        assertions: Vec::new(),
        literals: hop.caller.literals.clone(),
        attrs: hop.caller.attrs.clone(),
        nested_fn_names: hop.caller.nested_fn_names.clone(),
        let_bindings: hop.caller.let_bindings.clone(),
        generated: None,
    };
    let syntax = super::owner_pin::OwnerPinSyntax::default();
    super::owner_pin::same_file_free_helper_call_reaches_owner(&caller, owner, None, index, &syntax)
        && super::owner_pin::targeted_free_call_reaches_owner(&caller, owner, None, index, &syntax)
        && super::owner_pin::mapped_unit_enum_expectation(
            &hop.caller,
            test,
            assertion,
            &a,
            &b,
            expected,
            index,
        )
}

/// A mapped boolean result is discriminating only if the exact expected
/// literal is one of the two distinct literal branch outputs. The chain
/// authority separately establishes the condition and each forwarding hop.
pub(super) fn mapped_literal_entry_admitted(
    owner: &FunctionSummary,
    chain: &HelperChain,
    assertion: &OracleFact,
) -> bool {
    if !chain_forwards_owner_result(&owner.name, chain) {
        return false;
    }
    let Some(entry) = chain.hops.last() else {
        return false;
    };
    let Some([left, right]) = assertion_comparison_operands(&assertion.text) else {
        return false;
    };
    let expected = if super::owner_pin::direct_call_name(left) == Some(entry.caller.name.as_str()) {
        right
    } else if super::owner_pin::direct_call_name(right) == Some(entry.caller.name.as_str()) {
        left
    } else {
        return false;
    };
    let Some(expected) = super::helper_transfer::strict_literal(expected) else {
        return false;
    };
    if expected.contains('\\')
        || (expected.starts_with('"') && !super::owner_pin::is_string_literal(&expected))
        || (expected.starts_with('\'') && expected.len() != 3)
    {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&entry.caller.body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(list) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    let Some(ast::Expr::IfExpr(branch)) = list.tail_expr() else {
        return false;
    };
    let literal = |block: ast::BlockExpr| {
        let list = block.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        let expression = list.tail_expr()?;
        if !matches!(expression, ast::Expr::Literal(_)) {
            return None;
        }
        super::helper_transfer::strict_literal(&expression.syntax().text().to_string())
    };
    let Some(a) = branch.then_branch().and_then(literal) else {
        return false;
    };
    let Some(ast::ElseBranch::Block(other)) = branch.else_branch() else {
        return false;
    };
    let Some(b) = literal(other) else {
        return false;
    };
    if a.contains('\\') || b.contains('\\') {
        return false;
    }
    let equivalent = |value: &str| {
        if value.bytes().all(|c| c.is_ascii_digit()) && expected.bytes().all(|c| c.is_ascii_digit())
        {
            let normalize = |text: &str| text.trim_start_matches('0').to_string();
            normalize(value) == normalize(&expected)
        } else {
            value == expected
        }
    };
    equivalent(&a) || equivalent(&b)
}

/// The assertion's subject is one call of the chain's entry whose arguments
/// are whole literals, identifiers or paths, and the assertion names
/// neither the owner nor a second entry call.
fn assertion_names_one_entry_call(
    owner: &FunctionSummary,
    entry: &str,
    assertion: &OracleFact,
    test: Option<(&TestSummary, super::argument_fold::FoldScope<'_>)>,
) -> bool {
    assertion_names_one_entry_call_at_path(owner, entry, entry, assertion, test)
}

fn assertion_names_one_entry_call_at_path(
    owner: &FunctionSummary,
    entry: &str,
    path: &str,
    assertion: &OracleFact,
    test: Option<(&TestSummary, super::argument_fold::FoldScope<'_>)>,
) -> bool {
    let whole_entry = assertion_comparison_operands(&assertion.text).is_some_and(|operands| {
        operands.into_iter().any(|operand| {
            if path == entry {
                super::owner_pin::direct_call_name(operand) == Some(entry)
            } else {
                super::helper_transfer::operand_is_exact_call(operand, path)
            }
        })
    });
    let subject = assertion_subject(&assertion.text);
    let entry_calls = owner_call_argument_lists(&subject, entry);
    // #6780 review round 2: activation binds the first scalar buried in a
    // compound argument (`order_discount(std::cmp::max(10, 50))`,
    // `order_discount(10 * 2)`), so every entry argument must be a whole
    // literal, identifier or path, as on the owner-call path.
    whole_entry
        && entry_calls.len() == 1
        && entry_calls[0].1.iter().all(|argument| {
            let argument = argument.trim();
            argument_is_activation_fallback_shape(argument)
                    // RIPR-SPEC-0158 #21: activation binds the folded value,
                    // not a scalar buried in the arithmetic.
                    || test.is_some_and(|(test, scope)| {
                        super::argument_fold::folded_argument(&test.body, argument, scope)
                            .is_some()
                    })
        })
        && owner_call_count(&assertion.text, entry) == 1
        && !mentions_owner_call(&assertion.text, &owner.name)
}

/// `Some(prefix)` when `subject` is one whole call `a::b::name(..)` through a
/// module path of plain identifiers: the same shape as
/// `direct_call_name` with a non-empty path in front. The path is only
/// shape-checked here; the caller settles what it names.
fn path_qualified_whole_call<'a>(subject: &'a str, name: &str) -> Option<&'a str> {
    let subject = subject.trim();
    let open = subject.find('(')?;
    let head = subject[..open].trim_end();
    let prefix = head.strip_suffix(name)?.strip_suffix("::")?;
    let plain_path = !prefix.is_empty()
        && prefix.split("::").all(|segment| {
            let mut chars = segment.chars();
            chars
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
    if !plain_path {
        return None;
    }
    let call = &subject[prefix.len() + 2..];
    (super::owner_pin::direct_call_name(call) == Some(name)).then_some(prefix)
}

fn owner_call_count(text: &str, name: &str) -> usize {
    owner_call_argument_lists(text, name).len()
}

/// Whether `text` may hold any call of `name`: a plain call, or a turbofish
/// or macro spelling the plain argument reader cannot see (#15277 review).
/// It can only overcount, so the "no direct owner call" refusals read it.
fn mentions_owner_call(text: &str, name: &str) -> bool {
    owner_call_count(text, name) > 0
        || super::owner_pin::closure_adaptor::call_count(text, name) > 0
}

/// Activation already recorded a boundary `==` row bound down the chain
/// from this assertion's line (the transferred row carries the entry call's
/// text). Callers check `assertion_names_one_entry_call` first, before
/// computing the test's own rows. `activation` must hold only rows
/// recomputed from the assertion's own test.
fn assertion_observes_boundary_entry_call(
    owner: &FunctionSummary,
    entry: &str,
    assertion: &OracleFact,
    activation: &ActivationEvidence,
) -> bool {
    activation.observed_values.iter().any(|fact| {
        // The transferred row's provenance starts with the entry call's
        // line text. That line must hold this assertion, exactly one
        // entry call, and no direct owner call (#6780 review N1): a
        // same-line `is_bulk(10)` row must not pair a far wrapper pin.
        let call_line = fact.text.split(" | ").next().unwrap_or_default();
        fact.line == assertion.line
            && fact.value.contains(" == ")
            && call_line.contains(&assertion.text)
            && owner_call_count(call_line, entry) == 1
            && !mentions_owner_call(call_line, &owner.name)
    })
}

/// #6482: a borrowed check-helper assertion pairs with a boundary input the
/// test passes through that helper. In
///
/// ```text
/// fn check_pass(score: u32, want: bool) { assert_eq!(passes(score), want); }
/// #[test]
/// fn pass_mark_is_fifty() { check_pass(50, true); check_pass(49, false); }
/// ```
///
/// activation's `==` fact on the `check_pass(50, true)` line says that call
/// carries the boundary into the owner, and the assertion compares exactly
/// the owner call that receives it. Every condition fails closed:
///
/// - the helper calls the owner once, and that call is the asserted operand,
///   so the boundary call is the compared one;
/// - each of that call's arguments is one of the helper's own plain
///   parameters, passed unchanged (`passes(score + 1)` maps nothing);
/// - the activation fact sits on the line of an eager call to the helper
///   that is the only call expression on its line, so it describes that
///   call and that call runs;
/// - that call passes only scalar literals, with no comment or string
///   before it, and the fact's `parameter == value` matches the literal
///   that call itself feeds that owner parameter through the helper, so a
///   pooled fact from another file's same-line call through another helper
///   cannot stand in for it.
fn loan_pairs_boundary_call(
    owner: &FunctionSummary,
    test: &TestSummary,
    loan: &HelperLoan,
    assertion_text: &str,
    activation: &ActivationEvidence,
) -> bool {
    if loan.parameters.is_empty() || owner_call_count(&loan.helper, &owner.name) != 1 {
        return false;
    }
    // The owner call must be a whole compared operand: inside a block or
    // closure operand the parameter may be rebound before the call.
    let Some(compared) = assertion_comparison_operands(assertion_text) else {
        return false;
    };
    let Some(call) = compared
        .iter()
        .map(|operand| operand.trim())
        .find(|operand| operand.starts_with(&format!("{}(", owner.name)) && operand.ends_with(')'))
    else {
        return false;
    };
    let lists = owner_call_argument_lists(call, &owner.name);
    let [(_, arguments)] = lists.as_slice() else {
        return false;
    };
    if arguments.is_empty() {
        return false;
    }
    // `passes(score)` and not `passes(score) || other(..)`: the parentheses
    // opened after the name close at the operand's end.
    if delimited_contents_at(call, owner.name.len())
        .is_none_or(|contents| contents.len() + owner.name.len() + 2 != call.len())
    {
        return false;
    }
    if !arguments
        .iter()
        .all(|argument| loan.parameters.iter().any(|name| name == argument.trim()))
    {
        return false;
    }
    loan.call_lines.iter().any(|line| {
        // Every call fact on the line is the helper call: a call buried in a
        // macro (`assert!(passes(50) || true)`) or chained after it is
        // another source of the line's `==` fact.
        if crate::analysis::extract::line_at_call_budget(test.calls.iter(), *line) {
            return false;
        }
        let mut on_line = test.calls.iter().filter(|call| call.line == *line);
        let Some(helper_call) = on_line.next() else {
            return false;
        };
        if helper_call.name != loan.name
            || on_line.any(|call| call.name != loan.name || call.text != helper_call.text)
        {
            return false;
        }
        // Activation's facts are pooled across related tests and carry no
        // file, so a fact on this line may describe another file's call
        // through another helper. The call must therefore fix its own
        // values (only scalar literals: `check_pass(n, true)` may bind `n`
        // differently per test), and the fact must agree with the literal
        // this call itself feeds the owner's parameter. A comment or string
        // before the call could feed the argument parser foreign text.
        let Some(literals) = loan_call_literals(&helper_call.text, &loan.name) else {
            return false;
        };
        let fed = owner_parameter_literals(owner, arguments, loan, &literals);
        if fed.is_empty() {
            return false;
        }
        activation.observed_values.iter().any(|fact| {
            fact.line == *line
                && fact.file.as_ref().is_none_or(|file| *file == test.file)
                && matches!(fact.context, ValueContext::FunctionArgument)
                && !fact.text.is_empty()
                && fact.text.contains(&*helper_call.text)
                && fact_matches_fed_literals(&fact.value, &fed)
        })
    })
}

/// #9329: an assertion borrowed from the asserting entry of a method-hop
/// chain pairs with a boundary input the test passes through that helper.
/// The helper's body is one assertion whose operand is the method call, and
/// the chain below it forwards the owner's result unchanged
/// ([`asserting_method_entry`]), so the compared value is the owner's result.
/// Activation's transferred `==` row on the line of an eager call to the
/// helper (recomputed from this test alone) says that call carries the
/// boundary into the owner. Fail closed as [`loan_pairs_boundary_call`]: the
/// helper call must be the only call expression on its line, and the row's
/// terms must name owner parameters only.
fn entry_loan_pairs_boundary_call(
    owner: &FunctionSummary,
    test: &TestSummary,
    loan: &HelperLoan,
    own_rows: &ActivationEvidence,
) -> bool {
    let owner_parameters = function_parameters(owner);
    loan.eager_call_lines.iter().any(|line| {
        if crate::analysis::extract::line_at_call_budget(test.calls.iter(), *line) {
            return false;
        }
        // One call of the helper on the line; any other call there sits
        // inside that call's own arguments (`Size::kib(1)`), so the line's
        // activation row still describes this one call.
        let mut on_line = test.calls.iter().filter(|call| call.line == *line);
        let mut helper_calls = on_line.clone().filter(|call| call.name == loan.name);
        let (Some(helper_call), None) = (helper_calls.next(), helper_calls.next()) else {
            return false;
        };
        if on_line.any(|call| call.name != loan.name && !helper_call.text.contains(&*call.text))
            || owner_call_count(&helper_call.text, &loan.name) != 1
        {
            return false;
        }
        own_rows.observed_values.iter().any(|fact| {
            let call_line = fact.text.split(" | ").next().unwrap_or_default();
            fact.line == *line
                && call_line.contains(&*helper_call.text)
                && !fact.value.contains("||")
                && fact.value.split(" && ").all(|term| {
                    term.split_once(" == ").is_some_and(|(parameter, _)| {
                        owner_parameters.iter().any(|name| name == parameter.trim())
                    })
                })
        })
    })
}

/// RIPR-SPEC-0265 rule 1 pairing: the admitted adaptor tail whose closure
/// body is the changed comparison, and the literal boundary the closure
/// binding is compared with.
fn adaptor_element_boundary(probe: &Probe, tail: AdaptorTail) -> Option<(AdaptorTail, String)> {
    if !tail.closure_body_is(&probe.expression) {
        return None;
    }
    let (left, right) = comparison_operands(&probe.expression)?;
    let boundary = match (tail.reads_element(&left), tail.reads_element(&right)) {
        (true, false) => right,
        (false, true) => left,
        _ => return None,
    };
    super::owner_pin::closure_adaptor::literal_boundary(&boundary).map(|value| (tail, value))
}

/// RIPR-SPEC-0265 rule 1 same-test pairing: an admitted discriminating or
/// owner-pinned assertion of `test` compares one whole owner call whose
/// argument for the iterated parameter has a run that reaches the
/// boundary, directly or through a borrowed helper assertion's loan.
fn test_pairs_boundary_element(
    owner: &FunctionSummary,
    test: &TestSummary,
    element: &(AdaptorTail, String),
    assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    owner_pinned: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    helper_loan: &dyn Fn(&TestSummary, &OracleFact) -> Option<HelperLoan>,
    index: &RustIndex,
) -> bool {
    test.assertions.iter().any(|assertion| {
        if !assertion_admitted(test, assertion)
            || !(assertion_is_discriminating(assertion) || owner_pinned(test, assertion))
        {
            return false;
        }
        if !(test.start_line..=test.end_line).contains(&assertion.line) {
            return helper_loan(test, assertion).is_some_and(|loan| {
                loan_pairs_boundary_element(owner, test, &loan, &assertion.text, element)
            });
        }
        let operands = crate::analysis::extract::assertion_oracle_text(&assertion.text)
            .unwrap_or_else(|| assertion.text.clone());
        if !super::call_identity::boundary_owner_calls_resolve(
            index,
            owner,
            test,
            &operands,
            assertion.line,
        ) {
            return false;
        }
        whole_owner_call_operands(test, &assertion.text, owner, true)
            .iter()
            .any(|arguments| {
                arguments_feed_boundary_element(test, None, arguments, &assertion.text, element)
            })
    })
}

/// Whether one owner call's argument for the iterated parameter is, on some
/// run, a literal sequence that reaches the boundary value.
fn arguments_feed_boundary_element(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    arguments: &[String],
    site: &str,
    (tail, boundary): &(AdaptorTail, String),
) -> bool {
    arguments
        .get(tail.position)
        .and_then(|argument| argument_sequences(test, loan, argument, site))
        .is_some_and(|runs| {
            runs.iter()
                .any(|run| tail.run_reaches_boundary(run, boundary))
        })
}

/// [`loan_pairs_boundary_call`] for an element boundary: the borrowed
/// assertion compares one whole owner call whose iterated argument is a
/// helper parameter, and some eager call of the helper in the test passes a
/// literal sequence holding the boundary value.
fn loan_pairs_boundary_element(
    owner: &FunctionSummary,
    test: &TestSummary,
    loan: &HelperLoan,
    assertion_text: &str,
    element: &(AdaptorTail, String),
) -> bool {
    if loan.parameters.is_empty() || owner_call_count(&loan.helper, &owner.name) != 1 {
        return false;
    }
    whole_owner_call_operands(test, assertion_text, owner, false)
        .iter()
        .any(|arguments| {
            arguments_feed_boundary_element(test, Some(loan), arguments, assertion_text, element)
        })
}

/// The argument lists of the asserted operands that are exactly one whole
/// owner call: an `assert_eq!` / `assert_ne!` side, or the `assert!`
/// condition with at most one leading `!`. A call inside a larger operand
/// (`pos(&[0, 5])[1]`, `pos(xs).len()`, `pos(xs).is_empty()`) observes only
/// a projection of the owner's result, which may not tell the changed
/// closure value apart, so it never pairs with an element boundary
/// (RIPR-SPEC-0265 rule 1).
fn whole_owner_call_operands(
    test: &TestSummary,
    assertion_text: &str,
    owner: &FunctionSummary,
    qualified_resolved: bool,
) -> Vec<Vec<String>> {
    asserted_result_operands(test, assertion_text, owner)
        .iter()
        .filter_map(|operand| {
            let operand = operand.trim();
            let lists = owner_call_argument_lists(operand, &owner.name);
            let [(offset, arguments)] = lists.as_slice() else {
                return None;
            };
            // The direct assertion path has already resolved every owner call
            // against this test's imports and module. Preserve its qualified
            // spelling; helper loans retain their existing bare-call limit.
            let prefix = operand.get(..*offset)?;
            let bare_or_resolved_path = prefix.is_empty()
                || (qualified_resolved
                    && prefix.strip_suffix("::").is_some_and(|path| {
                        path.split("::").all(|segment| {
                            let segment = segment.strip_prefix("r#").unwrap_or(segment);
                            !segment.is_empty()
                                && segment.chars().enumerate().all(|(position, character)| {
                                    character == '_'
                                        || character.is_ascii_alphabetic()
                                        || (position > 0 && character.is_ascii_digit())
                                })
                        })
                    }));
            (bare_or_resolved_path
                && delimited_contents_at(operand, offset + owner.name.len()).is_some_and(
                    |contents| contents.len() + offset + owner.name.len() + 2 == operand.len(),
                ))
            .then(|| arguments.clone())
        })
        .collect()
}

fn asserted_result_operands(
    test: &TestSummary,
    assertion_text: &str,
    owner: &FunctionSummary,
) -> Vec<String> {
    match assertion_comparison_operands(assertion_text) {
        // An expected side that reaches the owner again compares the owner
        // with itself (`assert_eq!(pos(&[0]), pos(&[0]))`): nothing pairs.
        Some(compared) => {
            if compared.iter().all(|operand| {
                super::owner_pin::expected_reaches_owner(test, assertion_text, operand, &owner.name)
            }) {
                return Vec::new();
            }
            compared.iter().map(|operand| operand.to_string()).collect()
        }
        None => {
            let Some(index) = find_marker(assertion_text, "assert!(") else {
                return Vec::new();
            };
            let Some(inner) = delimited_contents_at(assertion_text, index + "assert!".len()) else {
                return Vec::new();
            };
            let condition = super::owner_pin::closure_adaptor::top_level_arguments(&inner)
                .into_iter()
                .next()
                .unwrap_or_default();
            let condition = condition.trim();
            vec![
                condition
                    .strip_prefix('!')
                    .map_or(condition, str::trim_start)
                    .to_string(),
            ]
        }
    }
}

/// Whether an activation value (`input == 10`, or a conjunction such as
/// `y == 0 && x == 0`) consists only of `parameter == literal` terms, each
/// naming an owner parameter and the very literal this call feeds it.
fn fact_matches_fed_literals(value: &str, fed: &[(String, String)]) -> bool {
    !value.contains("||")
        && value.split(" && ").all(|term| {
            term.split_once(" == ").is_some_and(|(parameter, literal)| {
                fed.iter().any(|(name, fed)| {
                    name == parameter.trim() && same_scalar_literal(fed, literal.trim())
                })
            })
        })
}

/// Two literals that spell one value. Only plain decimal integers are read
/// past their spelling (`10u32` and `10`, `1_000` and `1000`); a hex, octal,
/// binary, float or other form must match exactly, since a partial reader
/// would equate `0x10` with `0`.
pub(in crate::analysis) fn same_scalar_literal(fed: &str, literal: &str) -> bool {
    fed == literal
        || decimal_integer_value(fed)
            .is_some_and(|value| Some(value) == decimal_integer_value(literal))
}

/// `-?digits` with `_` separators and an optional integer type suffix,
/// as its canonical digits; `None` for any other spelling.
pub(in crate::analysis::classify) fn decimal_integer_value(text: &str) -> Option<String> {
    let (sign, rest) = text
        .strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest));
    let end = rest
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
        .unwrap_or(rest.len());
    let (digits, suffix) = rest.split_at(end);
    let digits: String = digits.chars().filter(|ch| *ch != '_').collect();
    let integer_suffix = [
        "", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    (!digits.is_empty() && !rest.starts_with('_') && integer_suffix.contains(&suffix))
        .then(|| format!("{sign}{digits}"))
}

/// #13037: whether `text` is exactly one whole decimal integer literal
/// (optional sign, `_` separators, integer type suffix), the only scalar
/// shape the multi-exit scalar return gates read past its spelling.
pub(in crate::analysis) fn is_whole_decimal_literal(text: &str) -> bool {
    decimal_integer_value(text).is_some()
}

/// The helper call's arguments when each is a whole scalar literal and no
/// comment or string precedes the call on its line; `None` otherwise.
pub(in crate::analysis) fn loan_call_literals(text: &str, helper: &str) -> Option<Vec<String>> {
    let prefix = &text[..text.find(&format!("{helper}("))?];
    if text.contains("//") || text.contains("/*") || prefix.contains(['"', '\'']) {
        return None;
    }
    let arguments = call_arguments(text, helper)?;
    (!arguments.is_empty()
        && arguments
            .iter()
            .all(|argument| argument_is_whole_scalar_literal(argument.trim())))
    .then(|| {
        arguments
            .iter()
            .map(|argument| argument.trim().to_string())
            .collect()
    })
}

/// `(owner parameter, literal)` for each owner parameter whose argument is a
/// helper parameter the call fills with a literal. Empty when the owner's
/// parameter list and its call's arguments do not line up one to one.
fn owner_parameter_literals(
    owner: &FunctionSummary,
    owner_arguments: &[String],
    loan: &HelperLoan,
    literals: &[String],
) -> Vec<(String, String)> {
    let owner_parameters = function_parameters(owner);
    if owner_parameters.len() != owner_arguments.len() || loan.parameters.len() != literals.len() {
        return Vec::new();
    }
    owner_parameters
        .into_iter()
        .zip(owner_arguments)
        .filter_map(|(parameter, argument)| {
            let slot = loan
                .parameters
                .iter()
                .position(|name| name == argument.trim())?;
            Some((parameter, literals[slot].clone()))
        })
        .collect()
}

pub(in crate::analysis) fn assertion_is_discriminating(assertion: &OracleFact) -> bool {
    matches!(assertion.strength, OracleStrength::Strong)
        || matches!(
            assertion.kind,
            OracleKind::ExactValue
                | OracleKind::WholeObjectEquality
                | OracleKind::ExactErrorVariant
        )
}

fn assertion_observes_boundary_owner_call(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &OracleFact,
    operands: &str,
    activation: &ActivationEvidence,
    index: &RustIndex,
) -> bool {
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    let subject = assertion_subject(operands);
    // With several occurrences on a captured line, literal activation must
    // belong to the call result the assertion actually observes (#13373).
    // Looking through a call argument or arithmetic can borrow an inner
    // boundary input even when the outer expression masks its result.
    let lists = if owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
        && (line_owner_call_count(test, assertion.line, owner) > 1
            || free_owner_calls_in_text(&subject, owner) > 1)
    {
        observed_free_owner_call_sites(&subject, owner, index)
    } else {
        observed_owner_call_sites(&subject, owner)
    };
    // #13037: a comparison guarded by `&& flag` pairs only with a call that
    // sits on the boundary and holds every guard. A guarded shape the rule
    // declines pairs with nothing: the readings below see the comparison
    // without its guards.
    if let Some(guarded) = super::activation::guarded_comparison(probe, owner) {
        return lists
            .iter()
            .try_fold(false, |any, arguments| {
                let values: Vec<Vec<String>> = arguments
                    .iter()
                    .map(|argument| pairing_argument_values(test, argument, scope))
                    .collect();
                guarded
                    .call_reaches_boundary(probe, owner, index, &values)
                    .map(|reached| any || reached)
            })
            .unwrap_or(false);
    }
    if lists
        .iter()
        .any(|arguments| argument_list_activates_boundary(probe, owner, test, arguments, scope))
    {
        return true;
    }
    // Line-level activation cannot tell two same-name calls apart. Use it
    // only when the assertion text names the owner once, inside an operand,
    // no other owner call shares the line (`let got = gate(10);
    // assert!(gate(50));`), and each compared argument is a literal,
    // identifier, or path. A compound compared argument can mint a false
    // activation `==` fact from a buried scalar (#6668); named constants
    // (`LIMIT`, `parcels::BULK_ITEMS`) and helper hops keep identifier /
    // path / literal compared arguments. An extra unrelated compound
    // argument (`make_context()`) does not block that path when every
    // identifier operand maps to a parameter. An unresolved operand (`let
    // amount = raw; amount >= threshold`) fail-closes to the whole argument
    // list. The call fact keeps the original text so it matches extracted
    // calls. For a free owner the counts read only bare or
    // module-qualified spellings; a same-named `Type::name(..)` or
    // `value.name(..)` call is never the owner's (#6713).
    lists.len() == 1
        && owner_call_sites(&assertion.text, owner).len() == 1
        && !crate::analysis::extract::line_at_call_budget(test.calls.iter(), assertion.line)
        && line_owner_call_count(test, assertion.line, owner) <= 1
        && owner_call_arguments_admit_activation_fallback(probe, owner, &lists[0])
        && activation_marks_boundary_call(
            activation,
            &CallFact {
                line: assertion.line,
                name: owner.name.clone(),
                text: assertion.text.clone().into(),
            },
            &test.file,
        )
}

/// Argument lists of the free-owner calls that an assertion on `line`
/// directly observes, read the way the probe path pairs a boundary input
/// with its assertion on a multi-occurrence line (#13373). The seam path
/// uses it to credit a second same-line call only when an assertion observes
/// that call's result (#14487): a call under an operator, inside another
/// call's arguments, or outside any assertion lends no input. Only the
/// test's own discriminating assertions count: an assertion credited from a
/// check helper on another file or line never shares the call's line, and a
/// weak or relational assertion (`assert!(ok(11))`, which the probe admits
/// only through its owner-return pin) does not add a row, so this reading is
/// never looser than the probe's pairing.
///
/// The assertion's whole text must sit on `line_text`, the call's captured
/// physical line: a multi-line assertion's continuation lines hold calls the
/// caller's line-scoped identity guard never read.
pub(in crate::analysis) fn observed_owner_call_rows_on_line(
    test: &TestSummary,
    line: usize,
    line_text: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Vec<Vec<String>> {
    if !(test.start_line..=test.end_line).contains(&line) {
        return Vec::new();
    }
    test.assertions
        .iter()
        .filter(|assertion| {
            let text = assertion.text.trim();
            assertion.line == line
                && assertion_is_discriminating(assertion)
                && !text.is_empty()
                && !text.contains('\n')
                && line_text.contains(text)
        })
        .flat_map(|assertion| {
            let operands = crate::analysis::extract::assertion_oracle_text(&assertion.text)
                .unwrap_or_else(|| assertion.text.clone());
            observed_free_owner_call_sites(&assertion_subject(&operands), owner, index)
        })
        .collect()
}

/// Directly observed free-owner returns in a multi-occurrence assertion.
/// Parentheses, tuples and non-repeated arrays retain their values. A call's
/// arguments, operators, projections and arbitrary wrappers
/// do not establish observation of a nested call's return. Definition identity
/// is still checked by the existing caller, not by this shape selection.
fn observed_free_owner_call_sites(
    subject: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Vec<Vec<String>> {
    let wrapped = format!("fn ripr_boundary_subject() {{ let _ = ({subject}); }}");
    let Some(parsed) = index.source_syntax.parse_fragment(&wrapped) else {
        return Vec::new();
    };
    let Some(value) = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|binding| binding.initializer())
    else {
        return Vec::new();
    };
    // Only the existing closed primitive type authority may make unary Not
    // value-preserving here; a nominal result may overload it to a constant.
    let builtin_bool = std::cell::OnceCell::new();
    let whole_owner_call = |mut value: ast::Expr| {
        while let ast::Expr::ParenExpr(paren) = value {
            let Some(inner) = paren.expr() else {
                return false;
            };
            value = inner;
        }
        let ast::Expr::CallExpr(call) = value else {
            return false;
        };
        let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
            return false;
        };
        callee
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == owner.name.as_str())
    };
    let mut pending = vec![value];
    let mut calls = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            ast::Expr::ParenExpr(inner) => pending.extend(inner.expr()),
            ast::Expr::PrefixExpr(prefix)
                if prefix.op_kind() == Some(ast::UnaryOp::Not)
                    && prefix.expr().is_some_and(whole_owner_call)
                    && *builtin_bool.get_or_init(|| {
                        super::owner_pin::declared_return_type(&owner.body).as_deref()
                            == Some("bool")
                            && super::owner_pin::builtin_type_unshadowed(
                                "bool",
                                index,
                                &index.call_identity_memos.receiver_pin_syntax,
                            )
                    }) =>
            {
                pending.extend(prefix.expr());
            }
            ast::Expr::TupleExpr(tuple) => pending.extend(tuple.fields()),
            ast::Expr::ArrayExpr(array) if array.semicolon_token().is_none() => {
                pending.extend(array.exprs());
            }
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    continue;
                };
                let Some(name) = callee
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                else {
                    continue;
                };
                if name.text() != owner.name.as_str() {
                    continue;
                }
                let text = call.syntax().text().to_string();
                let at = usize::from(
                    name.syntax().text_range().start() - call.syntax().text_range().start(),
                );
                let masked = crate::analysis::extract::mask_comments_and_strings(&text);
                if super::related_tests::is_free_function_call_at(&masked, at, &owner.name)
                    && let Some(arguments) = call.arg_list()
                {
                    calls.push(
                        arguments
                            .args()
                            .map(|arg| arg.syntax().text().to_string())
                            .collect(),
                    );
                }
            }
            _ => {}
        }
    }
    calls
}

/// Owner calls the test's call facts record on one line, counting each
/// distinct fact text once so per-line and per-call extraction agree. For
/// a free owner a same-named `Type::name(..)` or `value.name(..)` spelling
/// inside a fact text is not the owner's call (#6713).
/// Counts free-function owner calls spelled in `text` itself. A multi-line
/// assertion records only its opening line, so call facts keyed by physical
/// line can miss calls on continuation lines (`assert_eq!(\n band(band(9)),
/// 1\n)`); the assertion's own text is the authority there.
fn free_owner_calls_in_text(text: &str, owner: &FunctionSummary) -> usize {
    let name = owner.name.as_str();
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| super::related_tests::is_free_function_call_at(&masked, *at, name))
        .count()
}

fn line_owner_call_count(test: &TestSummary, line: usize, owner: &FunctionSummary) -> usize {
    let name = owner.name.as_str();
    let mut texts = test
        .calls
        .iter()
        .filter(|call| call.line == line && call.name == name)
        .map(|call| call.text.as_str())
        .collect::<Vec<_>>();
    texts.sort_unstable();
    texts.dedup();
    texts
        .into_iter()
        .map(|text| {
            if owner.impl_context == crate::analysis::facts::FunctionImplContext::Free {
                let masked = crate::analysis::extract::mask_comments_and_strings(text);
                masked
                    .match_indices(name)
                    .filter(|(at, _)| {
                        super::related_tests::is_free_function_call_at(&masked, *at, name)
                    })
                    .count()
                    .max(1)
            } else {
                owner_call_sites(text, owner).len().max(1)
            }
        })
        .sum()
}

/// An exact bool comparison reads this still-current boundary result as its
/// whole operand. The existing block-result producer resolves the actual tail;
/// a name inside a projection, diagnostic or unrelated block is not identity.
pub(in crate::analysis) fn assertion_reads_bound_boundary_bool(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &OracleFact,
    activation: &ActivationEvidence,
    index: &RustIndex,
) -> bool {
    let Some([left, right]) = assertion_comparison_operands(&assertion.text) else {
        return false;
    };
    let bound = boundary_bound_locals(
        probe,
        owner,
        test,
        activation,
        super::argument_fold::FoldScope::of_test(test, index),
        &|text, line| {
            super::call_identity::boundary_owner_calls_resolve(index, owner, test, text, line)
        },
        (assertion.line, None),
    );
    bound.iter().any(|name| {
        (left.trim() == name && matches!(right.trim(), "true" | "false"))
            || (right.trim() == name && matches!(left.trim(), "true" | "false"))
    })
}

fn assertion_observes_bound_name(operands: &str, bound_names: &[String]) -> bool {
    // A binding named only in a comment or string is not observed.
    let masked = crate::analysis::extract::mask_comments_and_strings(operands);
    bound_names.iter().any(|name| contains_ident(&masked, name))
}

fn boundary_bound_locals(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    activation: &ActivationEvidence,
    scope: super::argument_fold::FoldScope<'_>,
    calls_resolve: &dyn Fn(&str, usize) -> bool,
    before: (usize, Option<usize>),
) -> Vec<String> {
    // Last binding of a name wins so `let got = gate(10); let got = gate(100)`
    // does not keep the shadowed boundary result. A post-let mutation
    // (`got = ...`, `got += ...`, `&mut got`) voids the binding fail-closed:
    // the assertion no longer observes the boundary call's result (#7004).
    // Mask the whole body, then scan `;` statements in order, so a
    // newline-split reassignment (`got\n= true;`) still voids (#7042 item 4).
    // `let` registration requires the masked line to still look like a
    // `let`, so a string or comment line that merely contains
    // `let got = gate(10);` cannot replace a real binding. CallFact text
    // stays on the original line so a quoted boundary argument
    // (`gate("alpha")`) is still visible; mutation walks the mask.
    // Line-start `let` keeps an unmutated binding inside a block pairing.
    // Mutations after the observation must not void an earlier
    // assertion's valid pairing (#7042 item 1). Bindings are tracked per
    // brace depth so an inner block's mutation does not void an outer binding
    // (#7042 item 3).
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let masked_lines: Vec<&str> = masked.lines().collect();
    let mut last: Vec<(String, u32, bool, bool)> = Vec::new();
    let mut depth = 0u32;
    let mut pending = String::new();
    for (offset, original_line) in test.body.lines().enumerate() {
        let line_number = test.start_line + offset;
        if line_number > before.0 {
            break;
        }
        let masked_line = masked_lines.get(offset).copied().unwrap_or(original_line);
        // A helper may share its line with an earlier reassignment or a
        // later shadow. Stop at the actual call, keeping only its prefix.
        let (original_line, masked_line) = match before {
            (line, Some(column)) if line_number == line => {
                (&original_line[..column], &masked_line[..column])
            }
            _ => (original_line, masked_line),
        };
        let bound = let_binding_name(masked_line).and_then(|_| let_binding_name(original_line));
        if let Some(name) = bound.as_deref() {
            // Only this binding's initializer supplies its result. An
            // unrelated sibling call later on the same physical line must
            // not defeat an otherwise established owner boundary binding.
            // Identity and activation must read the same balanced span: a
            // semicolon inside a block or array is not its statement end.
            let statement_end = crate::analysis::value_resolution::top_level_semicolon(masked_line)
                .unwrap_or(original_line.len());
            let binding = original_line.get(..statement_end).unwrap_or(original_line);
            let call = CallFact {
                line: line_number,
                name: owner.name.clone(),
                text: binding.trim().to_string().into(),
            };
            let is_boundary =
                bound_result::boundary_call(binding, owner, &test.body).is_some_and(|result| {
                    calls_resolve(&result.text, line_number)
                        && owner_call_activates_boundary(
                            probe, owner, test, &call, activation, scope, &result,
                        )
                });
            if let Some(existing) = last
                .iter_mut()
                .find(|(tracked, bind_depth, _, _)| tracked == name && *bind_depth == depth)
            {
                existing.2 = is_boundary;
                existing.3 = true;
            } else {
                last.push((name.to_string(), depth, is_boundary, true));
            }
        }
        pending.push_str(masked_line);
        pending.push('\n');
        if masked_line.contains(';') {
            let mut statements: Vec<&str> = pending.split(';').collect();
            let incomplete = statements.pop().unwrap_or("");
            for statement in statements {
                void_mutated_bound_names(statement, depth, &mut last);
            }
            pending = incomplete.to_string();
        }
        let depth_before = depth;
        for ch in masked_line.chars() {
            match ch {
                '{' => depth = depth.saturating_add(1),
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if depth < depth_before {
            last.retain(|(_, bind_depth, _, _)| *bind_depth <= depth);
        }
    }
    if !pending.trim().is_empty() {
        void_mutated_bound_names(&pending, depth, &mut last);
    }
    visible_boundary_bindings(&last, depth)
}

/// Names of live boundary bindings visible at `depth` after the scan.
fn visible_boundary_bindings(last: &[(String, u32, bool, bool)], depth: u32) -> Vec<String> {
    let mut deepest: std::collections::BTreeMap<String, (u32, bool)> =
        std::collections::BTreeMap::new();
    for (name, bind_depth, is_boundary, alive) in last {
        if !*alive || *bind_depth > depth {
            continue;
        }
        let replace = deepest
            .get(name)
            .map(|(seen_depth, _)| *bind_depth >= *seen_depth)
            .unwrap_or(true);
        if replace {
            deepest.insert(name.clone(), (*bind_depth, *is_boundary));
        }
    }
    deepest
        .into_iter()
        .filter_map(|(name, (_, is_boundary))| is_boundary.then_some(name))
        .collect()
}

/// Void live bindings that this `;` statement reassigns or mutably borrows.
/// The defining `let name = ...` line is an assignment of the boundary
/// result, not a later mutation, so it is skipped for that name.
fn void_mutated_bound_names(statement: &str, depth: u32, last: &mut [(String, u32, bool, bool)]) {
    let defining = statement.lines().find_map(let_binding_name);
    let mut mutated = Vec::new();
    for (tracked, _, _, alive) in last.iter() {
        if !*alive {
            continue;
        }
        if defining.as_deref() == Some(tracked.as_str()) {
            continue;
        }
        if segment_mutates_bound_name(statement, tracked)
            && !mutated.iter().any(|seen| seen == tracked)
        {
            mutated.push(tracked.clone());
        }
    }
    for name in mutated {
        let Some(target_depth) = last
            .iter()
            .filter(|(tracked, bind_depth, _, alive)| {
                tracked == &name && *bind_depth <= depth && *alive
            })
            .map(|(_, bind_depth, _, _)| *bind_depth)
            .max()
        else {
            continue;
        };
        for (tracked, bind_depth, _, alive) in last.iter_mut() {
            if tracked == &name && *bind_depth == target_depth {
                *alive = false;
            }
        }
    }
}

fn let_binding_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("let")?;
    if rest
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect();
    if name.is_empty() || name == "_" || name.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    let after = rest.get(name.len()..)?.trim_start();
    let (before_eq, _) = after.split_once('=')?;
    let before_eq = before_eq.trim();
    (before_eq.is_empty() || before_eq.starts_with(':')).then_some(name)
}

/// True when the masked `;` segment reassigns or mutably borrows `name`
/// (#7004): `got = ...`, any compound assignment (`got += ...`), or
/// `&mut got`. Comparisons (`==`), match arms (`=>`), method calls, field
/// projections, and moves into a new `let` do not mutate. The defining
/// `let name = ...` occurrence reads as an assignment; the caller skips it.
fn segment_mutates_bound_name(segment: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut from = 0usize;
    while from < segment.len() {
        let Some(rel) = segment
            .get(from..)
            .and_then(|rest| find_ident_at(rest, name))
        else {
            return false;
        };
        let at = from + rel;
        if assigned_after(segment, at + name.len()) || mutably_borrowed_before(segment, at) {
            return true;
        }
        from = at + 1;
    }
    false
}

/// True when the identifier ending at `end` is assigned: followed by `=`
/// (but not `==` or `=>`) or by a compound assignment operator.
fn assigned_after(segment: &str, end: usize) -> bool {
    let rest = segment.get(end..).unwrap_or("").trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        return !after_eq.starts_with('=') && !after_eq.starts_with('>');
    }
    rest.starts_with("<<=")
        || rest.starts_with(">>=")
        || rest.as_bytes().first().is_some_and(|&op| {
            matches!(op, b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^')
                && rest.as_bytes().get(1) == Some(&b'=')
        })
}

/// True when the identifier starting at `at` is mutably borrowed: preceded
/// by the keyword `mut` (itself preceded by `&`), skipping whitespace.
fn mutably_borrowed_before(segment: &str, at: usize) -> bool {
    let before = segment.get(..at).unwrap_or("").trim_end();
    let Some(before_mut) = before.strip_suffix("mut") else {
        return false;
    };
    // `mut` must be the keyword, not the tail of a longer identifier.
    if before_mut
        .as_bytes()
        .last()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return false;
    }
    let mut trimmed = before_mut.trim_end();
    // A lifetime (`&'a mut`, `&'static mut`) sits between `&` and `mut`;
    // strip a quote-led name before checking for the receiver `&`. The
    // name must be non-empty identifier characters so a char literal or
    // stray quote cannot manufacture a borrow.
    if let Some(tick) = trimmed.rfind('\'')
        && let Some(name) = trimmed.get(tick + 1..)
        && !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !trimmed[..tick].ends_with('\'')
    {
        trimmed = trimmed[..tick].trim_end();
    }
    trimmed.as_bytes().last() == Some(&b'&')
}

fn owner_call_activates_boundary(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    call: &CallFact,
    activation: &ActivationEvidence,
    scope: super::argument_fold::FoldScope<'_>,
    result: &bound_result::BoundResult<'_>,
) -> bool {
    if call.name != owner.name {
        return false;
    }
    let sites = owner_call_sites(&result.text, owner);
    if let Some(arguments) = sites.first() {
        if argument_list_activates_boundary(probe, owner, test, arguments, scope) {
            return true;
        }
        // #13037: the guarded argument check above already read this call's
        // own guards and boundary; a line-level fact may belong to a sibling
        // call on the same line that holds the guards.
        if super::activation::guarded_comparison(probe, owner).is_some()
            || !owner_call_arguments_admit_activation_fallback(probe, owner, arguments)
        {
            return false;
        }
    }
    // A projected block tail cannot borrow an earlier discarded call's
    // line-level activation. Keep the original binding fact for the
    // unchanged nonblock fallback, never the shortened result text.
    !result.block_tail
        && sites.len() == 1
        && activation_marks_boundary_call(activation, call, &test.file)
}

/// Eager helper call statements in the test itself. Keep the syntax node
/// with its complete arguments so both the values and the observation
/// position belong to this call, even when the invocation spans lines.
pub(in crate::analysis) fn test_helper_call_arguments(
    test: &TestSummary,
    helper: &str,
    index: &RustIndex,
) -> Vec<(ast::CallExpr, Vec<String>)> {
    let body = index
        .source_syntax
        .parse_fragment(&test.body)
        .and_then(|parse| parse.tree().syntax().children().find_map(ast::Fn::cast))
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list());
    let Some(body) = body else { return Vec::new() };
    body.statements()
        .filter_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => statement.expr(),
            _ => None,
        })
        .chain(body.tail_expr())
        .filter_map(|expression| match expression {
            ast::Expr::CallExpr(call) if call.expr()?.syntax().text() == helper => {
                let arguments = call
                    .arg_list()?
                    .args()
                    .map(|arg| arg.syntax().text().to_string())
                    .collect();
                Some((call, arguments))
            }
            _ => None,
        })
        .collect()
}

/// A test-local asserting helper can receive the owner result as a value
/// (including a clone), or through an invoked zero-argument callback. Verify
/// the input of this argument's own call, independently of other statements.
/// Whether the workspace's own traits can supply a `clone` method that does
/// not return its receiver. Only the standard `Clone` keeps a `.clone()`
/// call transparent: a local trait's `clone` may return anything, so the
/// call's result is not the receiver's value.
fn workspace_supplies_nonstandard_clone(index: &RustIndex) -> bool {
    index.functions().iter().any(|function| {
        if function.name != "clone" {
            return false;
        }
        match &function.item.container {
            FunctionContainer::TraitImpl { trait_path, .. } => trait_path
                .rsplit("::")
                .next()
                .is_none_or(|trait_name| trait_name != "Clone"),
            FunctionContainer::Trait { trait_name } => trait_name != "Clone",
            _ => false,
        }
    })
}

pub(in crate::analysis) fn helper_argument_is_boundary_call(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    argument: &str,
    helper_call: &ast::CallExpr,
    activation: &ActivationEvidence,
    index: &RustIndex,
) -> bool {
    let argument = argument.trim();
    let expression = argument.strip_prefix("||").unwrap_or(argument).trim();
    if expression.ends_with(".clone()") && workspace_supplies_nonstandard_clone(index) {
        // The workspace's own trait can supply a `clone` that does not return
        // its receiver, so this call's result is not the owner's result and
        // cannot pair with the owner's boundary call.
        return false;
    }
    let expression = expression.strip_suffix(".clone()").unwrap_or(expression);
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    let resolves = |text: &str, line| {
        super::call_identity::boundary_owner_calls_resolve(index, owner, test, text, line)
    };
    let whole_owner_call = |text: &str| {
        super::owner_pin::direct_call_name(text) == Some(owner.name.as_str())
            || (owner.item.container == FunctionContainer::Free
                && path_qualified_whole_call(text, &owner.name).is_some())
    };
    let start = helper_call.syntax().text_range().start();
    let Some(prefix) = test.body.get(..usize::from(start)) else {
        return false;
    };
    let line = test.start_line + prefix.bytes().filter(|byte| *byte == b'\n').count();
    if argument_is_plain_identifier(expression) {
        // Only declarations preceding the observation can shadow the
        // line-start binding that boundary_bound_locals recognizes.
        let Some(function) = helper_call.syntax().ancestors().find_map(ast::Fn::cast) else {
            return false;
        };
        let preceding_bindings = function
            .syntax()
            .descendants()
            .filter(|node| node != function.syntax())
            .filter_map(|node| ast::AnyHasName::cast(node).and_then(|named| named.name()))
            .filter(|name| name.syntax().text_range().end() <= start && name.text() == expression)
            .count();
        if preceding_bindings != 1 {
            return false;
        }
        let column = prefix.rsplit('\n').next().map_or(0, str::len);
        return boundary_bound_locals(
            probe,
            owner,
            test,
            activation,
            scope,
            &|binding, line| {
                let initializer = binding
                    .split_once('=')
                    .map_or(binding, |(_, rhs)| rhs)
                    .trim();
                whole_owner_call(initializer)
                    && resolves(initializer, line)
                    && (line_owner_call_count(test, line, owner) <= 1
                        || owner_call_sites(initializer, owner).iter().any(|args| {
                            argument_list_activates_boundary(probe, owner, test, args, scope)
                        }))
            },
            (line, Some(column)),
        )
        .iter()
        .any(|name| name == expression);
    }
    if !whole_owner_call(expression) || !resolves(expression, line) {
        return false;
    }
    let calls = owner_call_sites(expression, owner);
    matches!(calls.as_slice(), [args] if argument_list_activates_boundary(
        probe, owner, test, args, scope
    ))
}

fn argument_list_activates_boundary(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    arguments: &[String],
    scope: super::argument_fold::FoldScope<'_>,
) -> bool {
    let arg_values: Vec<Vec<String>> = arguments
        .iter()
        .map(|argument| pairing_argument_values(test, argument, scope))
        .collect();
    let parameters = function_parameters(owner);
    // #13037: a guarded comparison is reached only by a call that holds
    // every guard, and its boundary operand is the comparison's alone (not
    // `5 && !x`).
    let guarded = super::activation::guarded_comparison(probe, owner);
    if guarded
        .as_ref()
        .is_some_and(|guarded| !guarded.guards_hold_in(&parameters, &arg_values))
    {
        return false;
    }
    let expression = guarded
        .as_ref()
        .map_or(probe.expression.as_str(), |guarded| guarded.comparison());
    let Some((left, right)) = comparison_operands(expression) else {
        return false;
    };
    let left_index = parameter_index(&parameters, &left);
    let right_index = parameter_index(&parameters, &right);
    if let (Some(left_index), Some(right_index)) = (left_index, right_index) {
        let left_values = arg_values.get(left_index).map(Vec::as_slice).unwrap_or(&[]);
        let right_values = arg_values
            .get(right_index)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        // Two columns of one constant-row table (#5328) meet only within one
        // row: `[(100, 99), (99, 100)]` holds 100 in each column but never
        // runs the call with both. A table column beside an rstest column is
        // two independent dimensions: every case runs every row, so any
        // overlap is reached.
        let table_column = |index: usize| {
            arguments.get(index).is_some_and(|argument| {
                crate::analysis::syntax::constant_table_column(&test.body, argument.trim())
                    .is_some()
            })
        };
        if left_values.len() > 1
            && right_values.len() > 1
            && table_column(left_index)
            && table_column(right_index)
        {
            return left_values.len() == right_values.len()
                && left_values
                    .iter()
                    .zip(right_values)
                    .any(|(left, right)| left == right);
        }
        return values_overlap(left_values, right_values);
    }
    if let Some(left_index) = left_index {
        let right_literals = extract_literals(&right);
        return values_overlap(
            arg_values.get(left_index).map(Vec::as_slice).unwrap_or(&[]),
            &right_literals,
        );
    }
    if let Some(right_index) = right_index {
        let left_literals = extract_literals(&left);
        return values_overlap(
            arg_values
                .get(right_index)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            &left_literals,
        );
    }
    false
}

fn assertion_subject(text: &str) -> String {
    for marker in ["assert_eq!(", "assert_ne!(", "assert_matches!(", "assert!("] {
        if let Some(index) = find_marker(text, marker)
            && let Some(open) = index.checked_add(marker.len().saturating_sub(1))
            && let Some(inner) = delimited_contents_at(text, open)
        {
            return inner;
        }
    }
    text.to_string()
}

/// Argument lists of the calls in `text` that can be calls of `owner`. A
/// module-level `fn` is called only by a bare or module-qualified spelling,
/// never by a same-named `Type::name(..)` or `value.name(..)` (#6713).
fn owner_call_sites(text: &str, owner: &FunctionSummary) -> Vec<Vec<String>> {
    positioned_owner_calls(text, owner)
        .into_iter()
        .map(|(_, arguments)| arguments)
        .collect()
}

fn positioned_owner_calls(text: &str, owner: &FunctionSummary) -> Vec<(usize, Vec<String>)> {
    let lists = owner_call_argument_lists(text, &owner.name);
    if owner.impl_context != crate::analysis::facts::FunctionImplContext::Free {
        return lists;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    lists
        .into_iter()
        .filter(|(at, _)| super::related_tests::is_free_function_call_at(&masked, *at, &owner.name))
        .collect()
}

/// The outer owner call is what the assertion observes. A nested invocation
/// can activate a boundary without its changed value surviving the outer call.
/// Keep full enumeration for activation/display; only this oracle consumer
/// excludes argument-nested calls from its subject list.
fn observed_owner_call_sites(text: &str, owner: &FunctionSummary) -> Vec<Vec<String>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut end = 0;
    let mut observed = Vec::new();
    for (at, arguments) in positioned_owner_calls(text, owner) {
        if at < end {
            continue;
        }
        let open = at + owner.name.len();
        let Some(inner) = delimited_contents_at(&masked, open) else {
            return Vec::new();
        };
        end = open + inner.len() + 2;
        observed.push(arguments);
    }
    observed
}

/// Owner calls in code only: a spelling inside a comment or string literal
/// (`/* gate(10) */`, `"gate(10)"`) is not a call. Positions come from the
/// length-preserving mask; arguments are read from the original text so
/// string arguments (`classify("word")`) keep their values. Each entry
/// carries the byte offset where the call's name starts, so callers can
/// re-check the call's spelling against the same mask.
fn owner_call_argument_lists(text: &str, name: &str) -> Vec<(usize, Vec<String>)> {
    let needle = format!("{name}(");
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut lists = Vec::new();
    let mut from = 0usize;
    while from < masked.len() {
        let Some(rel) = masked.get(from..).and_then(|rest| rest.find(&needle)) else {
            break;
        };
        let abs = from + rel;
        if abs > 0 {
            let before = masked.as_bytes()[abs - 1];
            if before.is_ascii_alphanumeric() || before == b'_' {
                from = abs + 1;
                continue;
            }
        }
        if let Some(arguments) = call_arguments(text.get(abs..).unwrap_or(""), name) {
            lists.push((abs, arguments));
        }
        from = abs + needle.len();
    }
    lists
}

fn contains_ident(text: &str, name: &str) -> bool {
    find_ident_at(text, name).is_some()
}

fn find_ident_at(text: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let mut from = 0usize;
    while from < text.len() {
        let rel = text.get(from..).and_then(|rest| rest.find(name))?;
        let abs = from + rel;
        let before_ok = abs == 0 || {
            let before = text.as_bytes()[abs - 1];
            !(before.is_ascii_alphanumeric() || before == b'_')
        };
        let end = abs + name.len();
        let after_ok = end >= text.len() || {
            let after = text.as_bytes()[end];
            !(after.is_ascii_alphanumeric() || after == b'_')
        };
        if before_ok && after_ok {
            return Some(abs);
        }
        from = abs + 1;
    }
    None
}

fn find_marker(text: &str, marker: &str) -> Option<usize> {
    let mut from = 0usize;
    while from < text.len() {
        let rel = text.get(from..).and_then(|rest| rest.find(marker))?;
        let abs = from + rel;
        let before_ok = abs == 0 || {
            let before = text.as_bytes()[abs - 1];
            !(before.is_ascii_alphanumeric() || before == b'_')
        };
        if before_ok {
            return Some(abs);
        }
        from = abs + 1;
    }
    None
}

/// Values pairing may treat as this argument's input. Unlike
/// [`owner_argument_values`], which collects every scalar token inside the
/// expression, this admits only the argument as a whole: a scalar literal
/// (including a type suffix), or a plain identifier resolved to a local /
/// rstest binding. Compound expressions that merely contain a boundary
/// token are empty; infection `==` facts remain the call-level path for
/// named constants whose arguments are themselves identifiers.
fn pairing_argument_values(
    test: &TestSummary,
    argument: &str,
    scope: super::argument_fold::FoldScope<'_>,
) -> Vec<String> {
    let trimmed = argument.trim();
    if argument_is_direct_pairing_shape(trimmed) {
        return owner_argument_values(test, trimmed);
    }
    // A parenthesized whole literal is that literal: a `#[test_case(10 =>
    // 90)]` row's synthesized comparison writes its argument as `(10)` so a
    // negated literal keeps its sign (RIPR-SPEC-0231).
    if let Some(inner) = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .map(str::trim)
        .filter(|inner| argument_is_whole_scalar_literal(inner))
    {
        return owner_argument_values(test, inner);
    }
    // RIPR-SPEC-0158 #21: arithmetic over the test's own literal bindings is
    // the whole argument's value, exactly as the literal it computes would be.
    super::argument_fold::folded_argument(&test.body, trimmed, scope)
        .into_iter()
        .collect()
}

fn argument_is_direct_pairing_shape(argument: &str) -> bool {
    !argument.is_empty()
        && (argument_is_plain_identifier(argument) || argument_is_whole_scalar_literal(argument))
}

/// Identifier or path (`LIMIT`, `parcels::BULK_ITEMS`) that may carry a
/// named-constant infection `==` fact. Calls such as `std::cmp::max(10, 50)`
/// are not paths.
fn argument_is_activation_fallback_shape(argument: &str) -> bool {
    argument_is_direct_pairing_shape(argument) || argument_is_path_identifier(argument)
}

fn argument_is_path_identifier(text: &str) -> bool {
    text.contains("::") && text.split("::").all(argument_is_plain_identifier)
}

fn owner_call_arguments_admit_activation_fallback(
    probe: &Probe,
    owner: &FunctionSummary,
    arguments: &[String],
) -> bool {
    if arguments.is_empty() {
        return false;
    }
    let Some((left, right)) = comparison_operands(&probe.expression) else {
        return false;
    };
    let parameters = function_parameters(owner);
    let compared: Vec<usize> = [left.as_str(), right.as_str()]
        .into_iter()
        .filter_map(|operand| parameter_index(&parameters, operand))
        .collect();
    // Compared parameters mint the false first-scalar `==` fact. Extra
    // arguments are not that producer, so `gate(LIMIT, make_context())`
    // still admits a named-constant equality. When an identifier operand
    // is not a parameter (`let amount = raw; amount >= threshold`), this
    // layer cannot see the alias without forking activation.rs, so the
    // whole list stays fail-closed. Helper hops also take that path.
    let unresolved_operand = [left.as_str(), right.as_str()].into_iter().any(|operand| {
        comparison_operand_needs_argument_slot(operand)
            && parameter_index(&parameters, operand).is_none()
    });
    let indices: Vec<usize> = if compared.is_empty() || unresolved_operand {
        (0..arguments.len()).collect()
    } else {
        compared
    };
    // A `slice.len()` operand over a parameter reads the cardinality of a
    // literal `&[..]` argument. Other literal slices in the call carry no
    // scalar for activation to mistake for the boundary, so they stay
    // admissible; the witness row itself is keyed to the receiver's position.
    let slice_len_operand = [left.as_str(), right.as_str()].into_iter().any(|operand| {
        operand
            .strip_suffix(".len()")
            .is_some_and(|receiver| parameter_index(&parameters, receiver).is_some())
    });
    indices.iter().all(|&idx| {
        arguments.get(idx).is_some_and(|argument| {
            let argument = argument.trim();
            argument_is_activation_fallback_shape(argument)
                || argument_names_boundary_parameter(
                    argument,
                    &parameters,
                    left.as_str(),
                    right.as_str(),
                )
                || (slice_len_operand && literal_slice_length(argument).is_some())
        })
    })
}

fn argument_names_boundary_parameter(
    argument: &str,
    parameters: &[String],
    left: &str,
    right: &str,
) -> bool {
    let argument = argument.trim().trim_start_matches('&').trim();
    [left, right].into_iter().any(|operand| {
        boundary_parameter_field_projection(parameters, operand)
            .is_some_and(|(parameter, _)| argument == parameter.trim())
    })
}

fn comparison_operand_needs_argument_slot(operand: &str) -> bool {
    let trimmed = operand.trim();
    !trimmed.is_empty() && !argument_is_whole_scalar_literal(trimmed)
}

fn argument_is_plain_identifier(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn argument_is_whole_scalar_literal(argument: &str) -> bool {
    if argument == "true" || argument == "false" {
        return true;
    }
    if argument_is_whole_quoted_literal(argument) {
        return true;
    }
    argument_is_whole_numeric_literal(argument)
}

/// True when `argument` is one numeric token (`10`, `-10`, `10u32`, `1.5e-3`),
/// not an expression that contains a number (`10-offset`, `10+1`).
fn argument_is_whole_numeric_literal(argument: &str) -> bool {
    if argument.is_empty() || argument.contains(char::is_whitespace) {
        return false;
    }
    let bytes = argument.as_bytes();
    let mut idx = usize::from(bytes.first() == Some(&b'-'));
    if idx >= bytes.len() || !bytes[idx].is_ascii_digit() {
        return false;
    }
    if bytes[idx] == b'0'
        && let Some(radix) = bytes.get(idx + 1).and_then(|marker| match marker {
            b'x' | b'X' => Some(16u32),
            b'o' | b'O' => Some(8),
            b'b' | b'B' => Some(2),
            _ => None,
        })
    {
        idx += 2;
        let digits_start = idx;
        while idx < bytes.len() && (bytes[idx] == b'_' || (bytes[idx] as char).is_digit(radix)) {
            idx += 1;
        }
        if idx == digits_start {
            return false;
        }
    } else {
        while idx < bytes.len() && (bytes[idx].is_ascii_digit() || bytes[idx] == b'_') {
            idx += 1;
        }
        if idx < bytes.len()
            && bytes[idx] == b'.'
            && bytes.get(idx + 1).is_some_and(|next| next.is_ascii_digit())
        {
            idx += 1;
            while idx < bytes.len() && (bytes[idx].is_ascii_digit() || bytes[idx] == b'_') {
                idx += 1;
            }
        }
        if idx < bytes.len() && (bytes[idx] == b'e' || bytes[idx] == b'E') {
            let mut exponent = idx + 1;
            if bytes
                .get(exponent)
                .is_some_and(|sign| *sign == b'+' || *sign == b'-')
            {
                exponent += 1;
            }
            let digits_start = exponent;
            while exponent < bytes.len()
                && (bytes[exponent].is_ascii_digit() || bytes[exponent] == b'_')
            {
                exponent += 1;
            }
            if exponent > digits_start {
                idx = exponent;
            }
        }
    }
    if idx < bytes.len() {
        if !bytes[idx].is_ascii_alphabetic() {
            return false;
        }
        while idx < bytes.len() {
            if !bytes[idx].is_ascii_alphanumeric() && bytes[idx] != b'_' {
                return false;
            }
            idx += 1;
        }
    }
    idx == bytes.len()
}

fn argument_is_whole_quoted_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some((&quote, rest)) = bytes.split_first() else {
        return false;
    };
    if quote != b'"' && quote != b'\'' {
        return false;
    }
    let mut escaped = false;
    for (offset, &byte) in rest.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == quote {
            return offset + 1 == rest.len();
        }
    }
    false
}

fn parameter_index(parameters: &[String], operand: &str) -> Option<usize> {
    parameters.iter().position(|parameter| parameter == operand)
}

fn values_overlap(left: &[String], right: &[String]) -> bool {
    !left.is_empty() && !right.is_empty() && left.iter().any(|value| right.contains(value))
}

/// Infection already recorded that this owner-call line sits on the boundary
/// (`left == right` from named constants, helper hops, or local bindings).
/// #14726: a row located in another file never marks this test's call.
/// Lines repeat across test files (`tests/a.rs:5` and `tests/b.rs:5`), so a
/// boundary input another file's test feeds would otherwise pair with an
/// assertion that never runs it. A row without a recorded file keeps the
/// line rule, as before.
fn activation_marks_boundary_call(
    activation: &ActivationEvidence,
    call: &CallFact,
    test_file: &std::path::Path,
) -> bool {
    activation.observed_values.iter().any(|fact| {
        fact.line == call.line
            && fact.file.as_deref().is_none_or(|file| file == test_file)
            && fact.value.contains(" == ")
            && activation_fact_text_pairs_call(fact.text.as_str(), call.text.as_str())
    })
}

/// Pair activation rows keyed by a bare owner call with assertions that embed
/// that call (`assert_eq!(owner(x), ..)`), and keep the existing superset match
/// when the row carries the full assertion text.
fn activation_fact_text_pairs_call(fact_text: &str, call_text: &str) -> bool {
    if fact_text.is_empty() {
        return true;
    }
    fact_text.contains(call_text) || call_text.contains(fact_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::facts::FunctionSourceRole;
    use crate::analysis::rust_index::{
        CallFact, LiteralFact, OracleFact, extract_identifier_tokens,
    };
    use std::path::PathBuf;

    // These units isolate semantic pairing of already-admitted oracle facts.
    // Public API/runtime controls exercise the real parser-backed admission.
    fn entry<'a>(
        chain: Option<&'a HelperChain>,
        rows: TestActivation<'a>,
    ) -> Option<WrapperEntryPairing<'a>> {
        chain.map(|chain| WrapperEntryPairing {
            chain,
            test_activation: rows,
            entry_admitted: &|_, _| true,
            entry_loan: &|_, _| None,
        })
    }

    fn pairing_with_admitted_oracles(
        probe: &Probe,
        owner: Option<&FunctionSummary>,
        tests: &[&TestSummary],
        activation: &ActivationEvidence,
    ) -> bool {
        let source = owner
            .map(|owner| owner.body.to_string())
            .unwrap_or_default();
        pairing_in_owner_file(probe, owner, tests, activation, &source)
    }

    /// [`pairing_with_admitted_oracles`] with the owner's file holding
    /// `source`, which the RIPR-SPEC-0265 `Vec` gate reads.
    fn pairing_in_owner_file(
        probe: &Probe,
        owner: Option<&FunctionSummary>,
        tests: &[&TestSummary],
        activation: &ActivationEvidence,
        source: &str,
    ) -> bool {
        let mut index = RustIndex::default();
        if let Some(owner) = owner {
            index.insert_file_only(
                owner.file.clone(),
                crate::analysis::rust_index::summarize_file(owner.file.clone(), source.to_string()),
            );
        }
        has_same_test_boundary_oracle_pairing(
            probe,
            owner,
            tests,
            activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            None,
            &index,
        )
    }

    // #13625: only a whole call through a plain module path is a qualified
    // entry spelling; anything else keeps the bare-name reading.
    #[test]
    fn path_qualified_whole_call_reads_only_a_whole_plain_path_call() {
        assert_eq!(
            path_qualified_whole_call("krate::inner::entry(10)", "entry"),
            Some("krate::inner")
        );
        assert_eq!(
            path_qualified_whole_call(" crate::entry (10) ", "entry"),
            Some("crate")
        );
        for refused in [
            "entry(10)",
            "other::entry(10).wrapping_add(1)",
            "krate::entry(10) * 0",
            "krate::entry_two(10)",
            "krate::sub_entry(10)",
            "Type::<T>::entry(10)",
            "x.krate::entry(10)",
            "::entry(10)",
            "krate::inner::entry",
        ] {
            assert_eq!(
                path_qualified_whole_call(refused, "entry"),
                None,
                "{refused}"
            );
        }
    }

    #[test]
    fn field_assignment_row_pairs_assert_eq_call_text() {
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 53,
                text: "is_stale(&manifest)".to_string(),
                value: "manifest.version == CURRENT".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        let call = CallFact {
            line: 53,
            name: "is_stale".into(),
            text: "assert_eq!(is_stale(&manifest), true);".into(),
        };
        assert!(activation_marks_boundary_call(
            &activation,
            &call,
            std::path::Path::new("tests/a.rs")
        ));
    }

    /// #14726: the same line in another test file is another call.
    #[test]
    fn located_row_marks_only_a_call_in_its_own_file() {
        let row = |file: Option<&str>| ActivationEvidence {
            observed_values: vec![ValueFact {
                file: file.map(PathBuf::from),
                line: 5,
                text: String::new(),
                value: "flag == \"--verbose\"".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        let call = CallFact {
            line: 5,
            name: "options_from_flag".into(),
            text: "assert!(options_from_flag(\"-v\").verbose);".into(),
        };
        let here = std::path::Path::new("tests/eval_reference.rs");
        assert!(activation_marks_boundary_call(
            &row(Some("tests/eval_reference.rs")),
            &call,
            here
        ));
        assert!(!activation_marks_boundary_call(
            &row(Some("tests/t.rs")),
            &call,
            here
        ));
        // A row with no recorded file keeps the line rule.
        assert!(activation_marks_boundary_call(&row(None), &call, here));
    }

    #[test]
    fn split_tests_do_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let boundary = test_summary(
            "boundary",
            "let _ = gate(10); let _ = gate(9);",
            vec![
                call("gate", "let _ = gate(10);"),
                call("gate", "let _ = gate(9);"),
            ],
            vec![],
            &["10", "9"],
        );
        let far = test_summary(
            "far",
            "assert_eq!(gate(100), true);",
            vec![call("gate", "assert_eq!(gate(100), true);")],
            vec![exact("assert_eq!(gate(100), true);")],
            &["100"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&boundary, &far],
                &ActivationEvidence::default(),
            ),
            "a no-oracle boundary call plus a far exact oracle must not pair"
        );
    }

    #[test]
    fn same_call_assert_eq_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let paired = test_summary(
            "paired_boundary",
            "assert_eq!(gate(10), true);",
            vec![call("gate", "assert_eq!(gate(10), true);")],
            vec![exact("assert_eq!(gate(10), true);")],
            &["10"],
        );
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "assert_eq!(gate(10), true) must pair"
        );
    }

    /// #6713: `Gate::gate(10)` in the assertion is not the free `gate`;
    /// the bare spelling on the same assertion is the control.
    #[test]
    fn same_named_type_path_call_does_not_pair_for_free_owner() {
        let probe = predicate_probe("input >= 10");
        let mut owner = gate_owner();
        owner.impl_context = crate::analysis::facts::FunctionImplContext::Free;
        let type_path = test_summary(
            "type_path_boundary",
            "let _ = gate(1); assert_eq!(Gate::gate(10), true);",
            vec![
                call("gate", "let _ = gate(1);"),
                call("gate", "assert_eq!(Gate::gate(10), true);"),
            ],
            vec![exact("assert_eq!(Gate::gate(10), true);")],
            &["1", "10"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&type_path],
                &ActivationEvidence::default(),
            ),
            "Gate::gate(10) must not pair for a free gate"
        );
        let bare = test_summary(
            "bare_boundary",
            "assert_eq!(Gate::gate(1), gate(10));",
            vec![call("gate", "assert_eq!(Gate::gate(1), gate(10));")],
            vec![exact("assert_eq!(Gate::gate(1), gate(10));")],
            &["1", "10"],
        );
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&bare],
                &ActivationEvidence::default(),
            ),
            "the bare gate(10) beside Gate::gate(1) must pair"
        );
    }

    #[test]
    fn buried_if_expression_argument_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let buried = test_summary(
            "buried_if",
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            )],
            vec![exact(
                "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            )],
            &["10", "50"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&buried],
                &ActivationEvidence::default(),
            ),
            "gate(if false {{ 10 }} else {{ 50 }}) evaluates to 50, so mentioning 10 must not pair"
        );
    }

    #[test]
    fn buried_max_call_argument_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let buried = test_summary(
            "buried_max",
            "assert_eq!(gate(std::cmp::max(10, 50)), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(std::cmp::max(10, 50)), true);",
            )],
            vec![exact("assert_eq!(gate(std::cmp::max(10, 50)), true);")],
            &["10", "50"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&buried],
                &ActivationEvidence::default(),
            ),
            "gate(std::cmp::max(10, 50)) evaluates to 50, so mentioning 10 must not pair"
        );
    }

    #[test]
    fn buried_if_expression_in_assert_bang_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let buried = test_summary(
            "buried_assert_bang",
            "assert!(gate(if false { 10 } else { 50 }));",
            vec![call("gate", "assert!(gate(if false { 10 } else { 50 }));")],
            vec![exact("assert!(gate(if false { 10 } else { 50 }));")],
            &["10", "50"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&buried],
                &ActivationEvidence::default(),
            ),
            "a bool-owner assert!(gate(if false {{ 10 }} else {{ 50 }})) pin must not pair from a buried literal"
        );
    }

    #[test]
    fn buried_if_expression_does_not_pair_via_activation_equality() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let buried = test_summary(
            "buried_if_activation",
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            )],
            vec![exact(
                "assert_eq!(gate(if false { 10 } else { 50 }), true);",
            )],
            &["10", "50"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(if false { 10 } else { 50 }), true); | first scalar"
                    .to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
            "a false activation == fact from a buried scalar must not restore pairing"
        );
    }

    #[test]
    fn subtraction_from_boundary_literal_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let subtracted = test_summary(
            "subtracted",
            "let offset = 1;\nassert_eq!(gate(10-offset), false);",
            vec![call("gate", "assert_eq!(gate(10-offset), false);")],
            vec![exact("assert_eq!(gate(10-offset), false);")],
            &["10", "1"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(10-offset), false); | first scalar".to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&subtracted],
                &ActivationEvidence::default(),
            ),
            "gate(10-offset) evaluates to 9 when offset is 1, so mentioning 10 must not pair"
        );
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&subtracted], &activation),
            "a false activation == fact from 10-offset must not restore pairing"
        );
    }

    #[test]
    fn local_bound_to_boundary_literal_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let paired = test_summary(
            "local_boundary",
            "let threshold = 10;\nassert_eq!(gate(threshold), true);",
            vec![call("gate", "assert_eq!(gate(threshold), true);")],
            vec![exact("assert_eq!(gate(threshold), true);")],
            &["10"],
        );
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "let threshold = 10; assert_eq!(gate(threshold), true) must pair"
        );
    }

    #[test]
    fn named_constant_activation_equality_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let paired = test_summary(
            "const_boundary",
            "assert_eq!(gate(LIMIT), true);",
            vec![call("gate", "assert_eq!(gate(LIMIT), true);")],
            vec![exact("assert_eq!(gate(LIMIT), true);")],
            &["10"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(LIMIT), true); | named constant".to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
            "gate(LIMIT) must pair when infection already recorded input == 10"
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "gate(LIMIT) must not pair from the identifier spelling alone"
        );
    }

    #[test]
    fn path_qualified_named_constant_activation_equality_pairs() {
        let probe = predicate_probe("items >= BULK_ITEMS");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::bulk_rate".to_string()),
            name: "bulk_rate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body:
                "pub fn bulk_rate(items: u32) -> u32 { if items >= BULK_ITEMS { 90 } else { 100 } }"
                    .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let paired = test_summary(
            "bulk_rate_boundary",
            "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);",
            vec![call(
                "bulk_rate",
                "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);",
            )],
            vec![exact("assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);")],
            &["90"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90); | argument names constant BULK_ITEMS"
                    .to_string(),
                value: "items == BULK_ITEMS".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
            "bulk_rate(parcels::BULK_ITEMS) must pair when infection recorded items == BULK_ITEMS"
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "parcels::BULK_ITEMS must not pair from the path spelling alone"
        );
    }

    #[test]
    fn named_constant_pairs_despite_compound_unrelated_argument() {
        let probe = predicate_probe("input >= 10");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: "pub fn gate(input: u32, context: u32) -> bool { input >= 10 }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let paired = test_summary(
            "const_with_context",
            "assert_eq!(gate(LIMIT, make_context()), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(LIMIT, make_context()), true);",
            )],
            vec![exact("assert_eq!(gate(LIMIT, make_context()), true);")],
            &["10"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(LIMIT, make_context()), true); | named constant".to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
            "gate(LIMIT, make_context()) must pair when infection recorded input == 10 on the compared parameter"
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "without the activation == fact, LIMIT plus a compound extra argument must not pair"
        );
    }

    #[test]
    fn compound_compared_argument_does_not_pair_via_unrelated_identifier() {
        let probe = predicate_probe("input >= 10");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: "pub fn gate(input: u32, marker: u32) -> bool { input >= 10 }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let buried = test_summary(
            "buried_with_marker",
            "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
            )],
            vec![exact(
                "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
            )],
            &["10", "50"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true); | first scalar"
                    .to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
            "a compound compared argument must not pair just because an extra argument is an identifier"
        );
    }

    #[test]
    fn aliased_operand_buried_literal_does_not_pair_via_activation() {
        let probe = predicate_probe("amount >= threshold");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body: "pub fn gate(raw: u32, threshold: u32) -> bool {\n    let amount = raw;\n    amount >= threshold\n}"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let buried = test_summary(
            "aliased_buried",
            "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
            vec![call(
                "gate",
                "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
            )],
            vec![exact(
                "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
            )],
            &["10", "50"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(if false { 10 } else { 50 }, 10), true); | first scalar"
                    .to_string(),
                value: "amount == threshold".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
            "a buried literal on an aliased input must not pair just because the named parameter is a literal"
        );
    }

    #[test]
    fn aliased_operand_named_constant_activation_still_pairs() {
        let probe = predicate_probe("amount >= threshold");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body: "pub fn gate(raw: u32, threshold: u32) -> bool {\n    let amount = raw;\n    amount >= threshold\n}"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let paired = test_summary(
            "aliased_const",
            "assert_eq!(gate(LIMIT, 10), true);",
            vec![call("gate", "assert_eq!(gate(LIMIT, 10), true);")],
            vec![exact("assert_eq!(gate(LIMIT, 10), true);")],
            &["10"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(gate(LIMIT, 10), true); | named constant".to_string(),
                value: "amount == threshold".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
            "gate(LIMIT, 10) must still pair on an aliased operand when every argument is a name or literal"
        );
    }

    #[test]
    fn typed_literal_argument_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let paired = test_summary(
            "typed_literal",
            "assert_eq!(gate(10u32), true);",
            vec![call("gate", "assert_eq!(gate(10u32), true);")],
            vec![exact("assert_eq!(gate(10u32), true);")],
            &["10"],
        );
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "assert_eq!(gate(10u32), true) is the boundary literal itself and must pair"
        );
    }

    #[test]
    fn same_test_split_calls_do_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mixed = test_summary(
            "mixed",
            "let _ = gate(10);\nassert_eq!(gate(100), true);",
            vec![
                call("gate", "let _ = gate(10);"),
                call("gate", "assert_eq!(gate(100), true);"),
            ],
            vec![exact("assert_eq!(gate(100), true);")],
            &["10", "100"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&mixed],
                &ActivationEvidence::default(),
            ),
            "boundary call and far oracle in the same test still need the oracle on the boundary call"
        );
    }

    #[test]
    fn same_line_split_calls_do_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mixed = test_summary(
            "mixed",
            "let _ = gate(10); assert_eq!(gate(100), true);",
            vec![
                call("gate", "let _ = gate(10); assert_eq!(gate(100), true);"),
                call("gate", "let _ = gate(10); assert_eq!(gate(100), true);"),
            ],
            vec![exact("let _ = gate(10); assert_eq!(gate(100), true);")],
            &["10", "100"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&mixed],
                &ActivationEvidence::default(),
            ),
            "a same-line unasserted boundary call plus a far exact oracle must not pair"
        );
    }

    #[test]
    fn irrelevant_argument_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: "pub fn gate(input: u32, marker: u32) -> bool { input >= 10 }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let far = test_summary(
            "far",
            "assert_eq!(gate(100, 10), true);",
            vec![call("gate", "assert_eq!(gate(100, 10), true);")],
            vec![exact("assert_eq!(gate(100, 10), true);")],
            &["100", "10"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&far],
                &ActivationEvidence::default(),
            ),
            "a boundary literal in an unused argument must not pair"
        );
    }

    #[test]
    fn shadowed_boundary_binding_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut shadowed = test_summary(
            "shadowed",
            "let got = gate(10);\nlet got = gate(100);\nassert_eq!(got, true);",
            vec![
                call("gate", "let got = gate(10);"),
                call("gate", "let got = gate(100);"),
            ],
            vec![exact("assert_eq!(got, true);")],
            &["10", "100"],
        );
        shadowed.calls[0].line = 1;
        shadowed.calls[1].line = 2;
        shadowed.assertions[0].line = 3;
        shadowed.end_line = 4;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&shadowed],
                &ActivationEvidence::default(),
            ),
            "asserting a binding that later shadows the boundary result must not pair"
        );
    }

    #[test]
    fn short_let_bound_name_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut bound = test_summary(
            "bound",
            "let x = gate(10);\nassert_eq!(x, true);",
            vec![call("gate", "let x = gate(10);")],
            vec![exact("assert_eq!(x, true);")],
            &["10"],
        );
        bound.calls[0].line = 1;
        bound.assertions[0].line = 2;
        bound.end_line = 3;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&bound],
                &ActivationEvidence::default(),
            ),
            "let x = gate(10); assert_eq!(x, true) must pair"
        );
    }

    #[test]
    fn let_bound_boundary_call_asserted_later_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut bound = test_summary(
            "bound",
            "let got = gate(10);\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        bound.calls[0].line = 1;
        bound.assertions[0].line = 2;
        bound.end_line = 3;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&bound],
                &ActivationEvidence::default(),
            ),
            "let got = gate(10); assert_eq!(got, true) must pair"
        );
    }

    #[test]
    fn typed_let_bound_boundary_call_asserted_later_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut bound = test_summary(
            "bound",
            "let got: bool = gate(10);\nassert_eq!(got, true);",
            vec![call("gate", "let got: bool = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        bound.calls[0].line = 1;
        bound.assertions[0].line = 2;
        bound.end_line = 3;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&bound],
                &ActivationEvidence::default(),
            ),
            "let got: bool = gate(10); assert_eq!(got, true) must pair"
        );
    }

    #[test]
    fn post_assertion_mutation_does_not_void_an_earlier_assertion_pairing() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut late_mut = test_summary(
            "late_mut",
            "let mut got = gate(10);\nassert_eq!(got, true);\ngot = false;",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        late_mut.calls[0].line = 1;
        late_mut.assertions[0].line = 2;
        late_mut.end_line = 4;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&late_mut],
                &ActivationEvidence::default(),
            ),
            "a mutation after the assertion must not void pairing for that assertion (#7042 item 1)"
        );
        let mut early_mut = test_summary(
            "early_mut",
            "let mut got = gate(10);\ngot = false;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        early_mut.calls[0].line = 1;
        early_mut.assertions[0].line = 3;
        early_mut.end_line = 4;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&early_mut],
                &ActivationEvidence::default(),
            ),
            "pre-assertion mutation must still void the binding (#7004 control)"
        );
    }

    #[test]
    fn block_comment_interior_mutation_does_not_void_the_binding() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut commented = test_summary(
            "commented",
            "let got = gate(10);\n/* got = true; */\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        commented.calls[0].line = 1;
        commented.assertions[0].line = 3;
        commented.end_line = 4;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&commented],
                &ActivationEvidence::default(),
            ),
            "a mutation-shaped substring inside a block comment must not void (#7042 item 2)"
        );
    }

    #[test]
    fn inner_block_mutation_does_not_void_an_outer_boundary_binding() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut nested = test_summary(
            "nested",
            "let got = gate(10);\n{\n    let mut got = false;\n    got = true;\n}\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        nested.calls[0].line = 1;
        nested.assertions[0].line = 6;
        nested.end_line = 7;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&nested],
                &ActivationEvidence::default(),
            ),
            "inner-scope mutation of a shadow name must not void the outer boundary binding (#7042 item 3)"
        );
        let mut inner_assert = test_summary(
            "inner_assert",
            "let got = gate(10);\n{\n    let got = true;\n    assert_eq!(got, true);\n}",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        inner_assert.calls[0].line = 1;
        inner_assert.assertions[0].line = 3;
        inner_assert.end_line = 5;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&inner_assert],
                &ActivationEvidence::default(),
            ),
            "an inner non-boundary shadow assertion must not pair through the outer boundary binding"
        );
        let mut sibling_blocks = test_summary(
            "sibling_blocks",
            "let got = gate(100);\n{\n    let got = gate(10);\n}\n{\n    assert_eq!(got, true);\n}",
            vec![
                call("gate", "let got = gate(100);"),
                call("gate", "let got = gate(10);"),
            ],
            vec![exact("assert_eq!(got, true);")],
            &["100", "10"],
        );
        sibling_blocks.calls[0].line = 1;
        sibling_blocks.calls[1].line = 2;
        sibling_blocks.assertions[0].line = 5;
        sibling_blocks.end_line = 6;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&sibling_blocks],
                &ActivationEvidence::default(),
            ),
            "a sibling block's boundary binding must not pair an outer far-input assertion"
        );
        let mut inner_borrow = test_summary(
            "inner_borrow",
            "let mut got = gate(10);\n{\n    let r = &mut got;\n    *r = true;\n}\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        inner_borrow.calls[0].line = 1;
        inner_borrow.assertions[0].line = 5;
        inner_borrow.end_line = 6;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&inner_borrow],
                &ActivationEvidence::default(),
            ),
            "a mutable borrow of an outer binding inside a block must void pairing"
        );
    }

    #[test]
    fn reassigned_boundary_binding_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut rebound = test_summary(
            "rebound",
            "let mut got = gate(10);\ngot = true;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        rebound.calls[0].line = 1;
        rebound.assertions[0].line = 3;
        rebound.end_line = 4;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&rebound],
                &ActivationEvidence::default(),
            ),
            "asserting a binding reassigned after the boundary call must not pair"
        );
        let same_line = test_summary(
            "same_line_rebound",
            "let got = gate(10); got = true; assert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&same_line],
                &ActivationEvidence::default(),
            ),
            "a same-line post-let reassignment voids the binding too"
        );
    }

    #[test]
    fn compound_assigned_boundary_binding_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut compounded = test_summary(
            "compounded",
            "let mut got = gate(10);\ngot |= true;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        compounded.calls[0].line = 1;
        compounded.assertions[0].line = 3;
        compounded.end_line = 4;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&compounded],
                &ActivationEvidence::default(),
            ),
            "asserting a binding compound-assigned after the boundary call must not pair"
        );
    }

    #[test]
    fn mutably_borrowed_boundary_binding_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut borrowed = test_summary(
            "borrowed",
            "let mut got = gate(10);\nlet r = &mut got;\n*r = true;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        borrowed.calls[0].line = 1;
        borrowed.assertions[0].line = 4;
        borrowed.end_line = 5;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&borrowed],
                &ActivationEvidence::default(),
            ),
            "asserting a binding mutably borrowed after the boundary call must not pair"
        );
    }

    #[test]
    fn lifetime_annotated_borrow_voids_the_binding() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut borrowed = test_summary(
            "borrowed_lifetime",
            "let mut got = gate(10);\nlet r = &'a mut got;\n*r = true;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        borrowed.calls[0].line = 1;
        borrowed.assertions[0].line = 4;
        borrowed.end_line = 5;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&borrowed],
                &ActivationEvidence::default(),
            ),
            "a lifetime-annotated mutable borrow must void the binding through the masked path"
        );
    }

    #[test]
    fn unmutated_let_mut_binding_still_pairs() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut bound = test_summary(
            "bound_mut",
            "let mut got = gate(10);\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        bound.calls[0].line = 1;
        bound.assertions[0].line = 2;
        bound.end_line = 3;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&bound],
                &ActivationEvidence::default(),
            ),
            "let mut alone must not void the binding"
        );
        let mut rebound_then_bound = test_summary(
            "rebound_then_bound",
            "let mut got = false;\ngot = true;\nlet got = gate(10);\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        rebound_then_bound.calls[0].line = 3;
        rebound_then_bound.assertions[0].line = 4;
        rebound_then_bound.end_line = 5;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&rebound_then_bound],
                &ActivationEvidence::default(),
            ),
            "a mutation before the boundary let must not void the fresh binding"
        );
    }

    #[test]
    fn newline_split_reassignment_voids_the_binding() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut split = test_summary(
            "newline_split_rebound",
            "let mut got = gate(10);\ngot\n= true;\nassert_eq!(got, true);",
            vec![call("gate", "let mut got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        split.calls[0].line = 1;
        split.assertions[0].line = 4;
        split.end_line = 5;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&split],
                &ActivationEvidence::default(),
            ),
            "got\\n= true must void the binding the same way got = true does"
        );
        let mut unmutated_multiline = test_summary(
            "unmutated_multiline",
            "let got = gate(10);\nassert_eq!(\n    got,\n    true\n);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(\n    got,\n    true\n);")],
            &["10"],
        );
        unmutated_multiline.calls[0].line = 1;
        unmutated_multiline.assertions[0].line = 2;
        unmutated_multiline.end_line = 6;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&unmutated_multiline],
                &ActivationEvidence::default(),
            ),
            "a multiline exact assertion on an unmutated binding must still pair"
        );
        let mut unmutated_block = test_summary(
            "unmutated_block",
            "if true {\n    let got = gate(10);\n    assert_eq!(got, true);\n}",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10"],
        );
        unmutated_block.calls[0].line = 2;
        unmutated_block.assertions[0].line = 3;
        unmutated_block.end_line = 5;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&unmutated_block],
                &ActivationEvidence::default(),
            ),
            "an unmutated let on its own line inside a block must still pair"
        );
    }

    #[test]
    fn quoted_boundary_argument_on_a_let_bound_call_still_pairs() {
        let probe = predicate_probe("input == \"alpha\"");
        let mut owner = gate_owner();
        owner.body = "pub fn gate(input: &str) -> bool { input == \"alpha\" }".into();
        let mut bound = test_summary(
            "quoted_bound",
            "let got = gate(\"alpha\");\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(\"alpha\");")],
            vec![exact("assert_eq!(got, true);")],
            &[],
        );
        bound.calls[0].line = 1;
        bound.assertions[0].line = 2;
        bound.end_line = 3;
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: "input == \"alpha\"".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&bound], &activation),
            "gate(\"alpha\") must keep the let-bound call on the boundary; masking is only for mutation"
        );
    }

    #[test]
    fn string_interior_let_does_not_replace_a_real_binding() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut off_boundary = test_summary(
            "string_let_false_credit",
            "let got = gate(5);\nlet _s = \"\nlet got = gate(10);\n\";\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(5);")],
            vec![exact("assert_eq!(got, true);")],
            &["5", "10"],
        );
        off_boundary.calls[0].line = 1;
        off_boundary.assertions[0].line = 5;
        off_boundary.end_line = 6;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&off_boundary],
                &ActivationEvidence::default(),
            ),
            "a let that exists only inside a string must not promote an off-boundary binding"
        );
        let mut real_boundary = test_summary(
            "string_let_no_clobber",
            "let got = gate(10);\nlet _s = \"\nlet got = gate(5);\n\";\nassert_eq!(got, true);",
            vec![call("gate", "let got = gate(10);")],
            vec![exact("assert_eq!(got, true);")],
            &["10", "5"],
        );
        real_boundary.calls[0].line = 1;
        real_boundary.assertions[0].line = 5;
        real_boundary.end_line = 6;
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&real_boundary],
                &ActivationEvidence::default(),
            ),
            "a string-interior let must not clobber a real unmutated boundary binding"
        );
    }

    #[test]
    fn segment_mutation_detector_reads_assignments_and_borrows() {
        for mutation in [
            "got = true",
            "got=true",
            "got = 1",
            "got += 1",
            "got -= 1",
            "got *= 2",
            "got /= 2",
            "got %= 2",
            "got &= mask",
            "got |= flag",
            "got ^= mask",
            "got <<= 1",
            "got >>= 1",
            "*got = true",
            "foo(); got = true",
        ] {
            assert!(
                segment_mutates_bound_name(mutation, "got"),
                "{mutation} must void got"
            );
        }
        for borrow in [
            "&mut got",
            "&mut  got",
            "& mut got",
            "&'a mut got",
            "&'static mut got",
            "&'_ mut got",
            "foo(&mut got)",
            "let r = &mut got",
            "let r: &'a mut bool = &mut got",
        ] {
            assert!(
                segment_mutates_bound_name(borrow, "got"),
                "{borrow} must void got"
            );
        }
        for innocent in [
            "assert_eq!(got, true)",
            "assert!(got == true)",
            "assert!(got != true)",
            "if got { true } else { false }",
            "match x { got => true }",
            "let x = got",
            "foo(got)",
            "got.foo()",
            "&got",
            "got + 1 == 2",
            "0..got",
        ] {
            assert!(
                !segment_mutates_bound_name(innocent, "got"),
                "{innocent} must not void got"
            );
        }
        assert!(!segment_mutates_bound_name("got0 = true", "got"));
        assert!(!segment_mutates_bound_name("mygot = true", "got"));
        assert!(!segment_mutates_bound_name("", "got"));
        assert!(!segment_mutates_bound_name("got = true", ""));
    }

    #[test]
    fn let_binding_name_requires_keyword_boundary_and_allows_type_ascription() {
        assert_eq!(
            let_binding_name("let got = gate(10);").as_deref(),
            Some("got")
        );
        assert_eq!(
            let_binding_name("let mut got = gate(10);").as_deref(),
            Some("got")
        );
        assert_eq!(
            let_binding_name("let got: bool = gate(10);").as_deref(),
            Some("got")
        );
        assert_eq!(
            let_binding_name("let mut got: bool = gate(10);").as_deref(),
            Some("got")
        );
        assert_eq!(let_binding_name("letter = gate(10);"), None);
        assert_eq!(let_binding_name("let_got = gate(10);"), None);
        assert_eq!(let_binding_name("let _ = gate(10);"), None);
    }

    #[test]
    fn pairing_argument_values_keep_direct_inputs_and_drop_buried_literals() {
        let local = test_summary(
            "local",
            "let threshold = 10;\nassert_eq!(gate(threshold), true);",
            vec![],
            vec![],
            &["10"],
        );
        assert_eq!(
            pairing_argument_values(
                &local,
                "10",
                crate::analysis::classify::argument_fold::FoldScope::default()
            ),
            vec!["10".to_string()]
        );
        assert_eq!(
            pairing_argument_values(
                &local,
                "10u32",
                crate::analysis::classify::argument_fold::FoldScope::default()
            ),
            vec!["10".to_string()]
        );
        assert_eq!(
            pairing_argument_values(
                &local,
                "-10",
                crate::analysis::classify::argument_fold::FoldScope::default()
            ),
            vec!["-10".to_string()]
        );
        assert!(
            pairing_argument_values(
                &local,
                "10-offset",
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "subtraction of a local is not the boundary literal"
        );
        assert!(argument_is_whole_numeric_literal("1.5e-3"));
        assert!(argument_is_whole_numeric_literal("-10"));
        assert!(argument_is_whole_numeric_literal("10u32"));
        assert!(!argument_is_whole_numeric_literal("10-offset"));
        assert!(!argument_is_whole_numeric_literal("10+1"));
        assert_eq!(
            pairing_argument_values(
                &local,
                "threshold",
                crate::analysis::classify::argument_fold::FoldScope::default()
            ),
            vec!["10".to_string()]
        );
        assert!(
            pairing_argument_values(
                &local,
                "if false { 10 } else { 50 }",
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "an if-expression that mentions 10 is not the boundary input"
        );
        assert!(
            pairing_argument_values(
                &local,
                "std::cmp::max(10, 50)",
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "a call that mentions 10 is not the boundary input"
        );
        assert!(
            pairing_argument_values(
                &local,
                "LIMIT",
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "an unresolved name is not a pairing argument; infection == facts cover named constants"
        );
        assert!(
            pairing_argument_values(
                &local,
                "parcels::BULK_ITEMS",
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "a path-qualified constant is not a pairing argument value; infection == facts cover it"
        );
        assert!(argument_is_path_identifier("parcels::BULK_ITEMS"));
        assert!(argument_is_activation_fallback_shape("parcels::BULK_ITEMS"));
        assert!(!argument_is_path_identifier("std::cmp::max(10, 50)"));
        assert!(!argument_is_activation_fallback_shape(
            "std::cmp::max(10, 50)"
        ));
    }

    #[test]
    fn two_parameter_equal_args_in_assert_eq_pair() {
        let probe = predicate_probe("amount >= discount_threshold");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::discounted_total".to_string()),
            name: "discounted_total".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body: "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 { amount }"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let paired = test_summary(
            "equality_threshold_discounts",
            "assert_eq!(discounted_total(100, 100), 90);",
            vec![call(
                "discounted_total",
                "assert_eq!(discounted_total(100, 100), 90);",
            )],
            vec![exact("assert_eq!(discounted_total(100, 100), 90);")],
            &["100", "90"],
        );
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "equal parameter arguments in the asserted owner call must pair"
        );
    }

    #[test]
    fn weak_assertion_on_boundary_call_does_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let weak = test_summary(
            "smoke",
            "assert!(gate(10));",
            vec![call("gate", "assert!(gate(10));")],
            vec![OracleFact {
                line: 1,
                text: "assert!(gate(10));".to_string(),
                kind: OracleKind::RelationalCheck,
                strength: OracleStrength::Weak,
                observed_tokens: extract_identifier_tokens("assert!(gate(10));"),
                ok_value_observed: None,
            }],
            &["10"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&weak],
                &ActivationEvidence::default(),
            ),
            "a weak oracle on the boundary call is not a discriminating pairing"
        );
    }

    #[test]
    fn activation_equality_fact_pairs_when_call_args_are_not_probe_literals() {
        let probe = predicate_probe("final_label == \"alpha\"");
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::classify".to_string()),
            name: "classify".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 9,
            end_line: 16,
            body: "pub fn classify(input: &str) -> &'static str { input }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let paired = test_summary(
            "word_label_is_word",
            "assert_eq!(classify(\"word\"), \"word\");",
            vec![call(
                "classify",
                "assert_eq!(classify(\"word\"), \"word\");",
            )],
            vec![exact("assert_eq!(classify(\"word\"), \"word\");")],
            &["word"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "assert_eq!(classify(\"word\"), \"word\"); | helper hop".to_string(),
                value: "final_label == \"alpha\"".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
            "an activation == fact on the asserted owner call must pair even when the call args are not the probe literals"
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&paired],
                &ActivationEvidence::default(),
            ),
            "without the activation == fact, classify(\"word\") must not pair against final_label == \"alpha\""
        );
    }

    fn wrapper_chain(wrapper_body: &str) -> HelperChain {
        let mut wrapper = gate_owner();
        wrapper.name = "order_discount".to_string();
        wrapper.id = SymbolId("src/lib.rs::order_discount".to_string());
        wrapper.body = wrapper_body.to_string().into();
        HelperChain {
            hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
                caller: wrapper,
                call_text: "if is_bulk(qty) {".to_string(),
                arguments: vec!["qty".to_string()],
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            }],
            stop_above: None,
        }
    }

    fn bulk_owner() -> FunctionSummary {
        let mut owner = gate_owner();
        owner.name = "is_bulk".to_string();
        owner.id = SymbolId("src/lib.rs::is_bulk".to_string());
        owner.body = "fn is_bulk(qty: u32) -> bool { 10 <= qty }"
            .to_string()
            .into();
        owner
    }

    fn transferred_boundary_row(line: usize, assertion: &str) -> ActivationEvidence {
        ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line,
                text: format!("{assertion} | exact input qty = 10; literal operand 10 = 10"),
                value: "qty == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        }
    }

    const FORWARDING_WRAPPER: &str =
        "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 0 }\n}";

    // #6694 / #6672: the wrapper's exact pin on the boundary input pairs with
    // the private helper's boundary when the wrapper forwards the helper's
    // result to its return and activation bound the row down the chain.
    #[test]
    fn forwarding_wrapper_oracle_pairs_with_the_helper_boundary() {
        let probe = predicate_probe("10 <= qty");
        let owner = bulk_owner();
        let assertion = "assert_eq!(order_discount(10), 5);";
        let test = test_summary(
            "ten_items_earn_the_bulk_discount",
            assertion,
            vec![call("order_discount", assertion)],
            vec![exact(assertion)],
            &["10", "5"],
        );
        let activation = transferred_boundary_row(1, assertion);
        let chain = wrapper_chain(FORWARDING_WRAPPER);
        let pairs = |chain: Option<&HelperChain>, activation: &ActivationEvidence| {
            has_same_test_boundary_oracle_pairing(
                &probe,
                Some(&owner),
                &[&test],
                activation,
                &|_, _| true,
                &|_, _| false,
                &|_, _| None,
                entry(chain, &|_| activation.clone()),
                &RustIndex::default(),
            )
        };
        assert!(pairs(Some(&chain), &activation));
        // Discriminating controls: no chain, no transferred boundary row,
        // or a wrapper that drops the helper's result never pair.
        assert!(!pairs(None, &activation));
        assert!(!pairs(Some(&chain), &ActivationEvidence::default()));
        let dropping = wrapper_chain(
            "pub fn order_discount(qty: u32) -> u32 {\n    let _ = is_bulk(qty);\n    5\n}",
        );
        assert!(!pairs(Some(&dropping), &activation));
    }

    #[test]
    fn wrapper_oracle_off_the_boundary_line_does_not_pair() {
        // The boundary row sits on a call with no oracle; the asserted
        // wrapper call is a far input on another line.
        let probe = predicate_probe("10 <= qty");
        let owner = bulk_owner();
        let boundary_call = "let _ = order_discount(10);";
        let far = "assert_eq!(order_discount(12), 5);";
        let mut far_oracle = exact(far);
        far_oracle.line = 2;
        let test = test_summary(
            "split",
            &format!("{boundary_call}\n{far}"),
            vec![call("order_discount", boundary_call)],
            vec![far_oracle],
            &["10", "12", "5"],
        );
        let activation = transferred_boundary_row(1, boundary_call);
        assert!(!has_same_test_boundary_oracle_pairing(
            &probe,
            Some(&owner),
            &[&test],
            &activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(Some(&wrapper_chain(FORWARDING_WRAPPER)), &|_| activation
                .clone()),
            &RustIndex::default(),
        ));
    }

    fn pairs_through_forwarding_wrapper(
        assertion: &str,
        activation: &ActivationEvidence,
        wrapper_body: &str,
    ) -> bool {
        let test = test_summary(
            "wrapper_pin",
            assertion,
            vec![call("order_discount", assertion)],
            vec![exact(assertion)],
            &["10"],
        );
        has_same_test_boundary_oracle_pairing(
            &predicate_probe("10 <= qty"),
            Some(&bulk_owner()),
            &[&test],
            activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(Some(&wrapper_chain(wrapper_body)), &|_| activation.clone()),
            &RustIndex::default(),
        )
    }

    // #6780 review N1: a same-line direct owner call at the boundary must
    // not pair a far wrapper pin through the line-level row.
    #[test]
    fn same_line_owner_row_does_not_pair_a_far_wrapper_pin() {
        let line = "let ok = is_bulk(10); assert_eq!(order_discount(3), 0);";
        let mut oracle = exact("assert_eq!(order_discount(3), 0);");
        oracle.line = 1;
        let test = test_summary(
            "same_line",
            line,
            vec![call("is_bulk", line), call("order_discount", line)],
            vec![oracle],
            &["10", "3", "0"],
        );
        assert!(!has_same_test_boundary_oracle_pairing(
            &predicate_probe("10 <= qty"),
            Some(&bulk_owner()),
            &[&test],
            &transferred_boundary_row(1, line),
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(Some(&wrapper_chain(FORWARDING_WRAPPER)), &|_| {
                transferred_boundary_row(1, line)
            }),
            &RustIndex::default(),
        ));
    }

    // #6780 review N2: the entry guard refuses a second entry call and an
    // assertion that also names the owner.
    #[test]
    fn entry_guard_refuses_repeated_entry_calls_and_owner_mentions() {
        let repeated = "assert_eq!(order_discount(10), order_discount(10));";
        assert!(!pairs_through_forwarding_wrapper(
            repeated,
            &transferred_boundary_row(1, repeated),
            FORWARDING_WRAPPER,
        ));
        // Two owner calls keep the owner-call fallback out of the way, so
        // only the entry path could pair here.
        let names_owner =
            "assert_eq!(order_discount(10), u32::from(is_bulk(1)) * 5 + u32::from(is_bulk(2)));";
        assert!(!pairs_through_forwarding_wrapper(
            names_owner,
            &transferred_boundary_row(1, names_owner),
            FORWARDING_WRAPPER,
        ));
        // #6780 review round 2: a scalar buried in a compound entry
        // argument is not the input the wrapper receives.
        for buried in [
            "assert_eq!(order_discount(std::cmp::max(10, 50)), 5);",
            "assert_eq!(order_discount(10 * 2), 5);",
            "assert_eq!(order_discount(10 + extra), 5);",
            "assert_eq!(order_discount(10.max(cap)), 5);",
        ] {
            assert!(
                !pairs_through_forwarding_wrapper(
                    buried,
                    &transferred_boundary_row(1, buried),
                    FORWARDING_WRAPPER,
                ),
                "{buried} must not pair"
            );
        }
        // Control: the plain pin pairs.
        let plain = "assert_eq!(order_discount(10), 5);";
        assert!(pairs_through_forwarding_wrapper(
            plain,
            &transferred_boundary_row(1, plain),
            FORWARDING_WRAPPER,
        ));
    }

    // #6780 review (CodeRabbit): a transferred boundary row from test A must
    // not pair test B's wrapper pin on the same line in another file. Both
    // write the same entry call text; only A binds `qty` to the boundary.
    #[test]
    fn another_tests_same_line_row_does_not_pair_the_wrapper_pin() {
        let probe = predicate_probe("10 <= qty");
        let owner = bulk_owner();
        let line = "assert_eq!(order_discount(qty), 5);";
        let mut boundary_test = test_summary(
            "boundary_input_without_admitted_oracle",
            &format!("let qty = 10;\n{line}"),
            vec![call("order_discount", line)],
            Vec::new(),
            &["10", "5"],
        );
        boundary_test.file = PathBuf::from("tests/a.rs");
        let mut far_oracle = exact(line);
        far_oracle.line = 2;
        let mut far_test = test_summary(
            "far_input_with_oracle",
            &format!("let qty = 3;\n{line}"),
            vec![call("order_discount", line)],
            vec![far_oracle],
            &["3", "5"],
        );
        far_test.file = PathBuf::from("tests/b.rs");
        // The run-wide row carries only line and text: it cannot name A.
        let run_wide = transferred_boundary_row(2, line);
        let own_rows = |test: &TestSummary| {
            if test.file == boundary_test.file && test.name == boundary_test.name {
                transferred_boundary_row(2, line)
            } else {
                ActivationEvidence::default()
            }
        };
        let chain = wrapper_chain(FORWARDING_WRAPPER);
        assert!(!has_same_test_boundary_oracle_pairing(
            &probe,
            Some(&owner),
            &[&boundary_test, &far_test],
            &run_wide,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(Some(&chain), &own_rows),
            &RustIndex::default(),
        ));
        // Control: the same far test pairs when its own rows hold the boundary.
        assert!(has_same_test_boundary_oracle_pairing(
            &probe,
            Some(&owner),
            &[&boundary_test, &far_test],
            &run_wide,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(Some(&chain), &|_| transferred_boundary_row(2, line)),
            &RustIndex::default(),
        ));
    }

    // #6780 review B1 / B3: a wrapper that rebinds the forwarded parameter,
    // or branches into a computed value, does not pair.
    #[test]
    fn rebinding_or_computed_branch_wrappers_do_not_pair() {
        let plain = "assert_eq!(order_discount(10), 5);";
        let row = transferred_boundary_row(1, plain);
        for body in [
            "pub fn order_discount(qty: u32) -> u32 {\n    let qty = qty * 2;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn order_discount(mut qty: u32) -> u32 {\n    qty += 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) { qty / 2 } else { 5 }\n}",
        ] {
            assert!(
                !pairs_through_forwarding_wrapper(plain, &row, body),
                "{body}"
            );
        }
    }

    /// #6713: a same-line receiver call `w.classify(..)` is not a second
    /// call of a free `classify`, so the line still names the free owner
    /// once and its activation `==` fact pairs. A non-free owner keeps
    /// counting both calls and refuses the line-level fallback.
    #[test]
    fn free_owner_line_fallback_ignores_same_named_receiver_call() {
        let probe = predicate_probe("final_label == \"alpha\"");
        let line = "assert_eq!(classify(\"word\"), w.classify(\"x\"));";
        let test = test_summary(
            "word_label",
            line,
            vec![call("classify", line)],
            vec![exact(line)],
            &["word"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: format!("{line} | helper hop"),
                value: "final_label == \"alpha\"".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        let mut owner = gate_owner();
        owner.name = "classify".to_string();
        owner.impl_context = crate::analysis::facts::FunctionImplContext::Free;
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
            "w.classify(..) is not a call of the free classify"
        );
        owner.impl_context = crate::analysis::facts::FunctionImplContext::Unknown;
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
            "an owner reachable through a receiver keeps both calls ambiguous"
        );
    }

    #[test]
    fn comments_and_strings_in_operands_do_not_pair() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let mut commented = test_summary(
            "commented",
            "let got = gate(10);\nassert_eq!(gate(50), true /* got */);",
            vec![
                call("gate", "let got = gate(10);"),
                call("gate", "assert_eq!(gate(50), true /* got */);"),
            ],
            vec![exact("assert_eq!(gate(50), true /* got */);")],
            &["10", "50"],
        );
        commented.calls[1].line = 2;
        commented.assertions[0].line = 2;
        commented.end_line = 3;
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&commented],
                &ActivationEvidence::default(),
            ),
            "a boundary binding named only in an operand comment must not pair"
        );
        let quoted = test_summary(
            "quoted",
            "assert_eq!(gate(50), true, \"{}\", \"gate(10)\"); assert_eq!(gate(50) /* gate(10) */, true);",
            vec![call("gate", "assert_eq!(gate(50) /* gate(10) */, true);")],
            vec![exact("assert_eq!(gate(50) /* gate(10) */, true);")],
            &["10", "50"],
        );
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&quoted],
                &ActivationEvidence::default(),
            ),
            "an owner call spelled inside a comment is not a boundary call"
        );
    }

    #[test]
    fn quoted_owner_text_on_the_line_keeps_the_activation_fallback() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let line = "let note = \"gate(50)\"; assert!(gate(n));";
        let quoted = test_summary(
            "quoted",
            line,
            vec![call("gate", line)],
            vec![exact("assert!(gate(n));")],
            &[],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&quoted], &activation),
            "a quoted owner spelling is not a second call on the line"
        );
    }

    #[test]
    fn a_line_at_the_call_fact_budget_keeps_the_activation_fallback_closed() {
        use crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let line = "assert!(gate(n));";
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        let with_facts = |count: usize| {
            test_summary(
                "budget",
                line,
                (0..count).map(|_| call("gate", line)).collect(),
                vec![exact(line)],
                &[],
            )
        };
        assert!(
            pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&with_facts(MAX_CALL_FACTS_PER_LINE - 1)],
                &activation
            ),
            "control: a line one fact under the budget keeps the fallback"
        );
        // Identical facts count once, so only the budget guard refuses.
        assert!(
            !pairing_with_admitted_oracles(
                &probe,
                Some(&owner),
                &[&with_facts(MAX_CALL_FACTS_PER_LINE)],
                &activation
            ),
            "a line at the budget may have dropped another owner call"
        );
    }

    #[test]
    fn a_fact_from_another_test_file_does_not_pair_a_loan_call_on_the_same_line() {
        let (test, assertion, loan, mut activation) = loan_case(CHECK, "check(10, true);", 2);
        // A fact that names its source file pairs only inside that file: a
        // second file's call on the same line with the same text is a
        // different call (#9509 review).
        activation.observed_values[0].file = Some(test.file.clone());
        assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
        activation.observed_values[0].file = Some(std::path::PathBuf::from("tests/other.rs"));
        assert!(!loan_pairs(&test, &assertion, &loan, &activation));
    }

    #[test]
    fn a_loan_call_line_at_the_call_fact_budget_does_not_pair() {
        use crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
        let (mut test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
        assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
        let helper_call = test.calls[0].clone();
        // Identical helper facts pass the "every fact is the helper call"
        // check, so only the budget guard can refuse the full line.
        test.calls
            .extend((1..MAX_CALL_FACTS_PER_LINE).map(|_| helper_call.clone()));
        assert!(!loan_pairs(&test, &assertion, &loan, &activation));
    }

    #[test]
    fn line_activation_does_not_pair_through_another_owner_call_on_the_line() {
        let probe = predicate_probe("input >= 10");
        let owner = gate_owner();
        let line = "let got = gate(10); assert!(gate(50));";
        let mixed = test_summary(
            "mixed",
            line,
            vec![call("gate", line), call("gate", line)],
            vec![exact("assert!(gate(50));")],
            &["10", "50"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        assert!(
            !pairing_with_admitted_oracles(&probe, Some(&owner), &[&mixed], &activation),
            "a boundary activation from gate(10) must not pair through the far assert!(gate(50)) on its line"
        );
        let alone = test_summary(
            "alone",
            "assert!(gate(50));",
            vec![call("gate", "assert!(gate(50));")],
            vec![exact("assert!(gate(50));")],
            &["50"],
        );
        assert!(
            pairing_with_admitted_oracles(&probe, Some(&owner), &[&alone], &activation),
            "a line holding only the asserted owner call keeps the activation fallback"
        );
    }

    #[test]
    fn nested_owner_input_cannot_lend_boundary_credit_to_a_masking_outer_call() {
        let probe = predicate_probe("input >= 10");
        let mut owner = gate_owner();
        // Exercise the parser-authenticated free-function route. The shared
        // synthetic owner deliberately defaults to unknown dispatch context.
        owner.impl_context = crate::analysis::facts::FunctionImplContext::Free;
        owner.item.container = crate::analysis::facts::FunctionContainer::Free;
        owner.body = "pub fn gate(input: u32) -> u32 { if input >= 10 { 2 } else { 1 } }".into();
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        for (text, oracle, paired) in [
            ("assert_eq!(gate(10), 2);", "assert_eq!(gate(10), 2);", true),
            (
                "assert_eq!(gate(gate(10)), 1);",
                "assert_eq!(gate(gate(10)), 1);",
                false,
            ),
            (
                "assert_eq!(gate (gate(10)), 1);",
                "assert_eq!(gate (gate(10)), 1);",
                false,
            ),
            (
                "assert_eq!(gate /* outer */ (gate(10)), 1);",
                "assert_eq!(gate /* outer */ (gate(10)), 1);",
                false,
            ),
            (
                "assert_eq!(gate(crate::gate(10)), 1);",
                "assert_eq!(gate(crate::gate(10)), 1);",
                false,
            ),
            (
                "assert_eq!(gate(gate(gate(10))), 1);",
                "assert_eq!(gate(gate(gate(10))), 1);",
                false,
            ),
            (
                "let _ = gate(10); assert_eq!(gate(50), 2);",
                "assert_eq!(gate(50), 2);",
                false,
            ),
            (
                "let _ = gate(gate(50)); assert_eq!(gate(10), 2);",
                "assert_eq!(gate(10), 2);",
                true,
            ),
        ] {
            let test = test_summary(
                "nested",
                text,
                vec![call("gate", text)],
                vec![exact(oracle)],
                &["10"],
            );
            assert_eq!(
                pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
                paired,
                "{text}"
            );
        }
    }

    #[test]
    fn table_columns_meet_within_a_row_and_rstest_cases_cross_every_row() {
        let probe = predicate_probe("left == right");
        let mut owner = gate_owner();
        owner.body = "pub fn gate(left: u32, right: u32) -> bool { left == right }".into();
        let call = |body: &str| test_summary("t", body, vec![], vec![], &[]);
        let arguments = ["left".to_string(), "right".to_string()];
        // One table, 100 in each column but never in the same row.
        let across = call(
            "fn t() {\n    for (left, right) in [(100, 99), (99, 100)] {\n        assert!(!gate(left, right));\n    }\n}",
        );
        assert!(!argument_list_activates_boundary(
            &probe,
            &owner,
            &across,
            &arguments,
            crate::analysis::classify::argument_fold::FoldScope::default()
        ));
        let within = call(
            "fn t() {\n    for (left, right) in [(100, 99), (100, 100)] {\n        assert!(gate(left, right) == (left == right));\n    }\n}",
        );
        assert!(argument_list_activates_boundary(
            &probe,
            &owner,
            &within,
            &arguments,
            crate::analysis::classify::argument_fold::FoldScope::default()
        ));
        // An rstest case column beside a table column: each case runs every
        // row, so `left = 100` meets the `right = 100` row.
        let mut crossed = call(
            "fn t(#[case] left: u32) {\n    for right in [99, 100] {\n        assert!(gate(left, right) == (left == right));\n    }\n}",
        );
        crossed.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(100)]".to_string(),
            "#[case(99)]".to_string(),
        ]
        .into();
        assert!(argument_list_activates_boundary(
            &probe,
            &owner,
            &crossed,
            &arguments,
            crate::analysis::classify::argument_fold::FoldScope::default()
        ));
    }

    fn predicate_probe(expression: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::gate".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }
    }

    /// #6482: `fn check(input: u32, want: bool) { assert_eq!(gate(input),
    /// want); }` called as `check(10, true)` on line 2 of the test.
    fn loan_case(
        helper: &str,
        call_text: &str,
        activation_line: usize,
    ) -> (TestSummary, OracleFact, HelperLoan, ActivationEvidence) {
        let assertion = OracleFact {
            line: 9,
            ..exact("assert_eq!(gate(input), want);")
        };
        let mut test = test_summary(
            "through_helper",
            call_text,
            vec![CallFact {
                line: 2,
                ..call("check", call_text)
            }],
            vec![assertion.clone()],
            &["10"],
        );
        test.calls.push(CallFact {
            line: 9,
            ..call("gate", "assert_eq!(gate(input), want);")
        });
        let loan = HelperLoan {
            name: "check".to_string(),
            helper: helper.to_string(),
            parameters: vec!["input".to_string(), "want".to_string()],
            call_lines: vec![2],
            eager_call_lines: Vec::new(),
        };
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: activation_line,
                text: format!("{call_text} | input"),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        (test, assertion, loan, activation)
    }

    const CHECK: &str = "fn check(input: u32, want: bool) { assert_eq!(gate(input), want); }";

    fn loan_pairs(
        test: &TestSummary,
        assertion: &OracleFact,
        loan: &HelperLoan,
        activation: &ActivationEvidence,
    ) -> bool {
        has_same_test_boundary_oracle_pairing(
            &predicate_probe("input >= 10"),
            Some(&gate_owner()),
            &[test],
            activation,
            &|_, _| true,
            &|_, _| false,
            &|_, candidate| (candidate == assertion).then(|| loan.clone()),
            None,
            &RustIndex::default(),
        )
    }

    /// A borrowed assertion names the helper's parameter `got`; the test's
    /// own `let got = gate(10);` is another binding. Neither the bound-name
    /// nor the direct-call path may pair it, only an approved loan (#6482).
    #[test]
    fn a_borrowed_assertion_pairs_only_through_its_loan() {
        let assertion = OracleFact {
            line: 9,
            ..exact("assert_eq!(got, true);")
        };
        let body = "let got = gate(10);\ncheck(gate(50));";
        let test = test_summary(
            "shared_name",
            body,
            vec![
                CallFact {
                    line: 1,
                    ..call("gate", "let got = gate(10);")
                },
                CallFact {
                    line: 2,
                    ..call("check", "check(gate(50));")
                },
            ],
            vec![assertion.clone()],
            &["10", "50"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 1,
                text: "let got = gate(10); | input".to_string(),
                value: "input == 10".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        let pairs = |test: &TestSummary| {
            has_same_test_boundary_oracle_pairing(
                &predicate_probe("input >= 10"),
                Some(&gate_owner()),
                &[test],
                &activation,
                &|_, _| true,
                &|_, _| false,
                &|_, _| None,
                None,
                &RustIndex::default(),
            )
        };
        assert!(!pairs(&test));
        // Control: the same assertion written in the test's own body pairs
        // through the bound name.
        let mut inline = test.clone();
        inline.assertions[0].line = 3;
        assert!(pairs(&inline), "control");
    }

    #[test]
    fn a_borrowed_helper_assertion_pairs_through_the_boundary_call() {
        let (test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
        assert!(loan_pairs(&test, &assertion, &loan, &activation));
        // Control: without the loan the helper's assertion names only the
        // helper's parameter, so nothing pairs.
        assert!(!has_same_test_boundary_oracle_pairing(
            &predicate_probe("input >= 10"),
            Some(&gate_owner()),
            &[&test],
            &activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            None,
            &RustIndex::default(),
        ));
    }

    #[test]
    fn a_borrowed_helper_assertion_pairs_only_on_an_exact_mapping() {
        let (test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
        // The boundary fact sits on another line than the helper's call.
        let (_, _, _, elsewhere) = loan_case(CHECK, "check(10, true);", 3);
        assert!(!loan_pairs(&test, &assertion, &loan, &elsewhere));
        // The call is not one the admission saw as eager and alone on its
        // line.
        let unlisted = HelperLoan {
            call_lines: Vec::new(),
            ..loan.clone()
        };
        assert!(!loan_pairs(&test, &assertion, &unlisted, &activation));
        // Parameters that cannot be mapped (a pattern or rebound name).
        let unmapped = HelperLoan {
            parameters: Vec::new(),
            ..loan.clone()
        };
        assert!(!loan_pairs(&test, &assertion, &unmapped, &activation));
        // A second owner call in the helper: the boundary may reach that one.
        let twice = HelperLoan {
            helper: "fn check(input: u32, want: bool) { let _ = gate(1); assert_eq!(gate(input), want); }"
                .to_string(),
            ..loan.clone()
        };
        assert!(!loan_pairs(&test, &assertion, &twice, &activation));
        // A computed or partial operand is not the parameter passed on.
        for text in [
            "assert_eq!(gate(input + 1), want);",
            "assert_eq!(gate(input) || other(), want);",
            "assert_eq!({ let input = 1; gate(input) }, want);",
        ] {
            let computed = OracleFact {
                line: 9,
                ..exact(text)
            };
            let mut computed_test = test.clone();
            computed_test.assertions = vec![computed.clone()];
            assert!(
                !loan_pairs(&computed_test, &computed, &loan, &activation),
                "{text}"
            );
        }
        // The test's call on that line names another function.
        let mut other_call = test.clone();
        other_call.calls[0].name = "other".to_string();
        assert!(!loan_pairs(&other_call, &assertion, &loan, &activation));
        // Another call shares the line (inside a macro the syntax scan
        // cannot see into): the line's fact may describe that call.
        let mut crowded = test.clone();
        crowded.calls.push(CallFact {
            line: 2,
            ..call("gate", "assert!(gate(10) || true);")
        });
        assert!(!loan_pairs(&crowded, &assertion, &loan, &activation));
        // A fact on the same line number that names another call (another
        // file's test, pooled into one activation) is not this call's.
        let mut foreign = activation.clone();
        foreign.observed_values[0].text = "let _ = gate(10); | input".to_string();
        assert!(!loan_pairs(&test, &assertion, &loan, &foreign));
        let mut untexted = activation.clone();
        untexted.observed_values[0].text = String::new();
        assert!(!loan_pairs(&test, &assertion, &loan, &untexted));
        // A zero-argument owner call maps no parameter.
        let empty = OracleFact {
            line: 9,
            ..exact("assert_eq!(gate(), want);")
        };
        let mut empty_test = test.clone();
        empty_test.assertions = vec![empty.clone()];
        assert!(!loan_pairs(&empty_test, &empty, &loan, &activation));
        // A helper call passing a local or computed input: another test's
        // identical call on the same line may bind it to a different value,
        // and its pooled fact would then pair this test's far input.
        for call_text in [
            "check(n, true);",
            "check(LIMIT + 1, true);",
            "check(n(), true);",
        ] {
            let (test, assertion, loan, activation) = loan_case(CHECK, call_text, 2);
            assert!(
                !loan_pairs(&test, &assertion, &loan, &activation),
                "{call_text}"
            );
        }
        // A comment or string before the call could feed the argument
        // parser text that is not this call's.
        for call_text in [
            "/* check(10, true) */ check(n, true);",
            "let _ = \"check(10, true)\"; check(n, true);",
        ] {
            let (test, assertion, loan, activation) = loan_case(CHECK, call_text, 2);
            assert!(
                !loan_pairs(&test, &assertion, &loan, &activation),
                "{call_text}"
            );
        }
        // A pooled fact for the same line and text whose value is not the
        // literal this call feeds the owner (another file's `check` with its
        // parameters swapped): `check(50, true)` feeds `input` 50, not 10.
        let (fifty, fifty_assertion, fifty_loan, mut swapped) =
            loan_case(CHECK, "check(50, true);", 2);
        swapped.observed_values[0].value = "input == 10".to_string();
        assert!(!loan_pairs(&fifty, &fifty_assertion, &fifty_loan, &swapped));
        // A typed literal feeds the same value the direct path reads:
        // `check(10u32, true)` pairs with `input == 10`, and `check(11u32,
        // true)` does not.
        let (typed, typed_assertion, typed_loan, typed_activation) =
            loan_case(CHECK, "check(10u32, true);", 2);
        assert!(loan_pairs(
            &typed,
            &typed_assertion,
            &typed_loan,
            &typed_activation
        ));
        let (eleven, eleven_assertion, eleven_loan, eleven_activation) =
            loan_case(CHECK, "check(11u32, true);", 2);
        assert!(!loan_pairs(
            &eleven,
            &eleven_assertion,
            &eleven_loan,
            &eleven_activation
        ));
        assert!(!same_scalar_literal("10", "ten"));
        // Only decimal integers read past their spelling: `0x10` is 16, not
        // the `0` a leading-digit reader would see.
        let (hex, hex_assertion, hex_loan, mut hex_zero) =
            loan_case(CHECK, "check(0x10, true);", 2);
        hex_zero.observed_values[0].value = "input == 0".to_string();
        assert!(!loan_pairs(&hex, &hex_assertion, &hex_loan, &hex_zero));
        assert!(same_scalar_literal("0x10", "0x10"));
        assert!(same_scalar_literal("1_000i64", "1000"));
        assert!(same_scalar_literal("-10i32", "-10"));
        for (fed, literal) in [
            ("0x10", "0"),
            ("0b1", "0"),
            ("1.5", "1"),
            ("1e3", "1"),
            ("10u32", "-10"),
        ] {
            assert!(!same_scalar_literal(fed, literal), "{fed} vs {literal}");
        }
        // A conjunction pairs only when every term is a literal the call
        // feeds (`gate(x, y)` reached with `check(0, 0)`).
        let fed = [
            ("x".to_string(), "0".to_string()),
            ("y".to_string(), "0".to_string()),
        ];
        assert!(fact_matches_fed_literals("y == 0 && x == 0", &fed));
        assert!(!fact_matches_fed_literals("y == 0 && x == 1", &fed));
        assert!(!fact_matches_fed_literals("y == 0 || x == 0", &fed));
        assert!(!fact_matches_fed_literals("y == 0 && x > 0", &fed));
        assert!(!fact_matches_fed_literals("y == 0 && z == 0", &fed));
        // The fact must name the owner parameter that literal reaches.
        let mut renamed = activation.clone();
        renamed.observed_values[0].value = "other == 10".to_string();
        assert!(!loan_pairs(&test, &assertion, &loan, &renamed));
        assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
    }

    /// RIPR-SPEC-0265 rule 1 pairing: an admitted assertion pairs with
    /// the element boundary when its owner call's literal sequence reaches
    /// the boundary; another run, an unread argument, a constant boundary
    /// or a consumer outside the rule does not pair.
    #[test]
    fn adaptor_element_boundary_pairs_only_a_run_that_reaches_it() {
        let pairs = |tail: &str, expression: &str, assertion: &str| {
            let mut owner = gate_owner();
            owner.body = format!("pub fn gate(xs: &[i32]) -> usize {{ {tail} }}").into();
            owner.item.has_body = true;
            let test = test_summary(
                "element",
                assertion,
                vec![call("gate", assertion)],
                vec![exact(assertion)],
                &[],
            );
            pairing_with_admitted_oracles(
                &predicate_probe(expression),
                Some(&owner),
                &[&test],
                &ActivationEvidence::default(),
            )
        };
        let filter = "xs.iter().filter(|&&x| x > 0).count()";
        assert!(pairs(filter, "x > 0", "assert_eq!(gate(&[-1, 0, 3]), 1);"));
        assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[3, 7]), 2);"));
        assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&v), 1);"));
        assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[0; 2]), 0);"));
        // An expected side that reaches the owner compares it with itself.
        assert!(!pairs(
            filter,
            "x > 0",
            "assert_eq!(gate(&[0, 3]), gate(&[0, 3]));"
        ));
        assert!(!pairs(
            filter,
            "x > 0",
            "assert_ne!(gate(&[0, 3]), gate(&[5]) + 1);"
        ));
        // A bound expected side is read through the test's parsed `let`s,
        // pinned end to end in `tests/iterator_adaptor_propagation.rs`.
        // A boundary that is not one whole decimal literal is never read
        // from its leading digits (`0x10` is not 0, `1e3` is not 1).
        for (owner, expression, assertion) in [
            (
                "xs.iter().filter(|&&x| x > 0x10).count()",
                "x > 0x10",
                "assert_eq!(gate(&[0, 20]), 1);",
            ),
            (
                "xs.iter().filter(|&&x| x > 0x7f).count()",
                "x > 0x7f",
                "assert_eq!(gate(&[0, 200]), 1);",
            ),
            (
                "xs.iter().filter(|&&x| x > 1e3).count()",
                "x > 1e3",
                "assert_eq!(gate(&[1, 2000]), 1);",
            ),
        ] {
            assert!(!pairs(owner, expression, assertion), "{expression}");
        }
        // A hex element never reads as a decimal one.
        assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[0x0, 3]), 1);"));
        // A same-file constant boundary is not read here (fail closed).
        assert!(!pairs(
            "xs.iter().filter(|&&x| x > LIMIT).count()",
            "x > LIMIT",
            "assert_eq!(gate(&[0]), 0);"
        ));
        // `map` + `count` ignores the closure value.
        assert!(!pairs(
            "xs.iter().map(|&x| x > 0).count()",
            "x > 0",
            "assert_eq!(gate(&[0]), 1);"
        ));
        // Only a whole owner call pairs: an index, `len` or `is_empty` of
        // the result is a projection that may not tell `>` from `>=`.
        let map = "xs.iter().map(|&x| x > 0).collect::<Vec<_>>()";
        assert!(pairs(
            map,
            "x > 0",
            "assert_eq!(gate(&[0, 5]), [false, true]);"
        ));
        assert!(pairs(
            map,
            "x > 0",
            "assert_ne!([true, true], gate(&[0, 5]));"
        ));
        for projection in [
            "assert_eq!(gate(&[0, 5])[1], true);",
            "assert_eq!(gate(&[0, 5]).len(), 2);",
            "assert!(!gate(&[0, 5]).is_empty());",
            "assert_eq!(gate(&[0, 5]).first(), Some(&false));",
        ] {
            assert!(!pairs(map, "x > 0", projection), "{projection}");
        }
        // `any` stops at 5 before the boundary element decides.
        let any = "xs.iter().any(|&x| x > 0)";
        assert!(pairs(any, "x > 0", "assert_eq!(gate(&[-2, 0]), false);"));
        assert!(!pairs(any, "x > 0", "assert_eq!(gate(&[5, 0]), true);"));
        // The `assert!` condition, with at most one `!`, is the operand.
        assert!(pairs(any, "x > 0", "assert!(!gate(&[-2, 0]));"));
        assert!(!pairs(any, "x > 0", "assert!(gate(&[-2, 0]) == false);"));
    }

    /// RIPR-SPEC-0265: activation's element fact on a `let` line never
    /// makes the bound local a boundary local; `r[1]` and `r.len()`
    /// observe projections that cannot tell `x > 0` from `x >= 0`.
    #[test]
    fn adaptor_element_fact_never_pairs_a_bound_projection() {
        let mut owner = gate_owner();
        owner.body =
            "pub fn gate(xs: &[i32]) -> Vec<bool> { xs.iter().map(|&x| x > 0).collect() }".into();
        owner.item.has_body = true;
        let pairs = |assertion: &str, bound: bool| {
            let call_line = if bound {
                "let r = gate(xs);"
            } else {
                assertion
            };
            let body = if bound {
                format!(
                    "fn element() {{\n    for xs in [&[0, 5]] {{\n        {call_line}\n        {assertion}\n    }}\n}}"
                )
            } else {
                format!(
                    "fn element() {{\n    for xs in [&[0, 5]] {{\n        {assertion}\n    }}\n}}"
                )
            };
            let mut oracle = exact(assertion);
            oracle.line = if bound { 4 } else { 3 };
            let mut owner_call = call("gate", call_line);
            owner_call.line = 3;
            let test = test_summary(
                "element",
                &body,
                vec![owner_call],
                vec![oracle],
                &["0", "5"],
            );
            let activation = ActivationEvidence {
                observed_values: vec![ValueFact {
                    file: None,
                    line: 3,
                    text: format!("{call_line} | element x = 0 of xs"),
                    value: "x == 0".to_string(),
                    context: ValueContext::FunctionArgument,
                }],
                missing_discriminators: Vec::new(),
            };
            pairing_with_admitted_oracles(
                &predicate_probe("x > 0"),
                Some(&owner),
                &[&test],
                &activation,
            )
        };
        assert!(pairs("assert_eq!(gate(xs), [false, true]);", false));
        assert!(!pairs("assert_eq!(r[1], true);", true));
        assert!(!pairs("assert_eq!(r.len(), 2);", true));
        assert!(!pairs("assert_eq!(gate(xs)[1], true);", false));
    }

    /// RIPR-SPEC-0265: a `collect` into a `Vec` the owner's file rebinds
    /// pairs no element boundary, through the same gate as the pin.
    #[test]
    fn adaptor_element_boundary_refuses_a_rebound_vec() {
        let mut owner = gate_owner();
        owner.body =
            "pub fn gate(xs: &[i32]) -> Vec<bool> { xs.iter().map(|&x| x > 0).collect() }".into();
        owner.item.has_body = true;
        let assertion = "assert_eq!(gate(&[0, 5]), [false, true]);";
        let test = test_summary(
            "element",
            assertion,
            vec![call("gate", assertion)],
            vec![exact(assertion)],
            &[],
        );
        let pairs = |items: &str| {
            pairing_in_owner_file(
                &predicate_probe("x > 0"),
                Some(&owner),
                &[&test],
                &ActivationEvidence::default(),
                &format!("{}\n{items}", owner.body),
            )
        };
        assert!(pairs(""));
        assert!(!pairs("type Vec<T> = std::collections::BTreeSet<T>;"));
        assert!(!pairs("use std::collections::BTreeSet as Vec;"));
    }

    fn gate_owner() -> FunctionSummary {
        FunctionSummary {
            id: SymbolId("src/lib.rs::gate".to_string()),
            name: "gate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: "pub fn gate(input: u32) -> bool { input >= 10 }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        }
    }

    fn test_summary(
        name: &str,
        body: &str,
        calls: Vec<CallFact>,
        assertions: Vec<OracleFact>,
        literals: &[&str],
    ) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/gate.rs"),
            start_line: 1,
            end_line: 4,
            body: body.into(),
            calls: calls.into(),
            assertions,
            literals: literals
                .iter()
                .map(|value| LiteralFact {
                    line: 1,
                    value: (*value).to_string(),
                })
                .collect::<Vec<_>>()
                .into(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    #[test]
    fn mentions_owner_call_sees_a_turbofish_owner_call() {
        // #15277 review: the #6780 "assertion holds no direct owner call"
        // refusal must see `owner::<u8>(3)`, while the exact `!= 1` helper
        // counts keep reading plain calls only.
        assert!(mentions_owner_call(
            "assert_eq!(wrapper(10), owner::<u8>(3));",
            "owner"
        ));
        assert!(mentions_owner_call(
            "assert_eq!(wrapper(10), owner(3));",
            "owner"
        ));
        assert!(!mentions_owner_call("assert_eq!(wrapper(10), 3);", "owner"));
        assert_eq!(owner_call_count("owner::<u8>(2)", "owner"), 0);
    }

    #[test]
    fn a_turbofish_block_tail_meets_the_local_binding_refusal() {
        // #15277: `gate::<u8>(5)` is the same bare call as `gate(5)`, so a
        // test-local `gate` that could capture it refuses the block tail. A
        // module-path call cannot be captured by a local binding.
        let mut owner = gate_owner();
        owner.item.container = crate::analysis::facts::FunctionContainer::Free;
        let shadowed = "fn t() { let gate = |x: u32| x > 3; let n = { gate::<u8>(5) }; }";
        let clean = "fn t() { let n = { gate::<u8>(5) }; }";
        assert!(
            bound_result::boundary_call("let n = { gate::<u8>(5) }", &owner, shadowed).is_none(),
            "a turbofish block tail beside a local `gate` must not bind the owner result"
        );
        assert!(
            bound_result::boundary_call("let n = { gate::<u8>(5) }", &owner, clean)
                .is_some_and(|result| result.block_tail && result.text == "gate::<u8>(5)"),
            "a turbofish block tail with no local `gate` binds the owner result"
        );
        assert!(
            bound_result::boundary_call(
                "let n = { m::gate(5) }",
                &owner,
                "fn t() { let gate = |x: u32| x > 3; let n = { m::gate(5) }; }",
            )
            .is_some_and(|result| result.block_tail),
            "a module-path block tail is not captured by a local `gate`"
        );
    }

    fn call(name: &str, text: &str) -> CallFact {
        CallFact {
            line: 1,
            name: name.to_string(),
            text: text.to_string().into(),
        }
    }

    fn exact(text: &str) -> OracleFact {
        OracleFact {
            line: 1,
            text: text.to_string(),
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
            observed_tokens: extract_identifier_tokens(text),
            ok_value_observed: None,
        }
    }
}
