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
use super::slice_boundary::{literal_slice_length, pairs_empty_vec_argument};
use super::text::delimited_contents_at;
use crate::analysis::syntax::HelperLoan;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;
#[cfg(test)]
use crate::value_origins::LocatedValueFact as ValueFact;
use ra_ap_syntax::ast::{HasArgList, HasName};
use ra_ap_syntax::{AstNode, ast};

mod binder_scope;
mod bound_result;
mod folded_operand;
mod literal_cast;

/// A whole returned comparison with a sibling gate needs an observed call on
/// which the old and new Boolean results differ. Read both results from the
/// same asserted operands so another call cannot lend its input or oracle.
///
/// `grouped` also reads a comparison in parentheses, `!(x > 100) || flag`
/// (#21403). The caller asks that only of a finding that would read `exposed`,
/// so a gap stays the gap it was.
pub(in crate::analysis) fn unpaired_return_gate(
    grouped: bool,
    probe: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    index: &RustIndex,
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<String> {
    use super::owner_pin::short_circuit::ShortCircuitTail;
    let old = probe.before.as_deref()?;
    let _ = grouped;
    let expression =
        super::owner_pin::short_circuit::unpaired_return_expression(&owner.body, &probe.expression);
    let chain_text = super::owner_pin::short_circuit::unpaired_chain_text(&expression);
    let masked_expression = crate::analysis::extract::mask_comments_and_strings(&chain_text);
    if probe.family != ProbeFamily::ReturnValue
        || super::owner_pin::short_circuit::unpaired_operator(&masked_expression).is_none()
    {
        return None;
    }
    if !grouped
        && !super::owner_pin::short_circuit::unpaired_return_mask_refusal_applies(&chain_text)
    {
        return None;
    }
    let after = ShortCircuitTail::parse_unpaired_return(&owner.body, &expression, grouped)?;
    let before_text = super::owner_pin::short_circuit::unpaired_before_expression(
        &expression,
        probe.after.as_deref(),
        old,
    );
    let before = after.with_unpaired_chain(&before_text)?;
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
                        true,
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
                        && call_arguments(call, &owner.name).is_some_and(|args| {
                            change.paired_through_gate(test, &args, line, &owner.name)
                        })
                })
        })
    });
    (!paired).then(|| format!("Propagation unknown: no observed call establishes a changed return through the Boolean gate `{}`", change.gate_name))
}

/// #16114: a returned integer-threshold move (`x > 100` to `x > 102`) whose
/// separating input is not the `==` boundary pairs when one test holds an
/// admitted discriminating oracle on an owner call whose own literal input
/// separates the old and new comparison (`assert!(!thr(101))`). The input and
/// the asserted call are one text, so a bare call or a far pin elsewhere
/// cannot lend either side.
/// #20914: a moved comparison constant (`CAP` from 10 to 12 beside `n > CAP`
/// to `n >= CAP`) pairs when one test holds an admitted discriminating
/// oracle on an owner call whose literal input separates the two versions
/// when each side is read with its own constant (`assert!(!over(11))`).
pub(in crate::analysis) fn moved_constant_oracle_pairs(
    moved: &super::MovedConstant,
    view: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    index: &RustIndex,
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
    pinned: impl Fn(&TestSummary, &OracleFact) -> Option<Vec<usize>>,
) -> bool {
    tests.iter().any(|test| {
        let sole = sole_owner_call(test, &owner.name);
        test.assertions.iter().any(|assertion| {
            if (test.start_line..=test.end_line).contains(&assertion.line)
                && admitted(test, assertion)
                && super::call_identity::boundary_owner_calls_resolve(
                    index,
                    owner,
                    test,
                    &assertion.text,
                    assertion.line,
                )
                && !compared_operands_mask_owner_call(test, owner, assertion, index)
                && moved.assertion_call_separates_in_test(
                    view,
                    owner,
                    test,
                    &assertion.text,
                    assertion.line,
                    false,
                )
            {
                return true;
            }
            sole.as_ref().is_some_and(|(call, line, reads)| {
                pinned(test, assertion).is_some_and(|pin_lines| {
                    !reads.is_empty()
                        && reads.iter().all(|read| pin_lines.contains(read))
                        && pin_lines.iter().all(|pin| pin > line)
                }) && super::call_identity::boundary_owner_calls_resolve(
                    index, owner, test, call, *line,
                ) && !compared_operands_mask_owner_call(test, owner, assertion, index)
                    && moved.assertion_call_separates_in_test(view, owner, test, call, *line, true)
            })
        })
    })
}

pub(in crate::analysis) fn threshold_move_oracle_pairs(
    view: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    index: &RustIndex,
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
    pinned: impl Fn(&TestSummary, &OracleFact) -> Option<Vec<usize>>,
) -> bool {
    tests.iter().any(|test| {
        let sole = sole_owner_call(test, &owner.name);
        test.assertions.iter().any(|assertion| {
            if (test.start_line..=test.end_line).contains(&assertion.line)
                && admitted(test, assertion)
                && super::call_identity::boundary_owner_calls_resolve(
                    index,
                    owner,
                    test,
                    &assertion.text,
                    assertion.line,
                )
                && super::activation::assertion_call_separates_threshold_move(
                    view,
                    owner,
                    &assertion.text,
                )
            {
                return true;
            }
            // The test names the owner once, in `let got = owner(2);`, and
            // every later read of `got` is on the test lines of one admitted
            // owner pin (`assert_eq!(got, true)`, or a check helper's call
            // `check(got, true)?`): the pin can only observe that one call,
            // so the call's own literal input is the paired boundary input.
            // Any second mention of the owner (a far call, a fn value, a
            // qualified path) declines.
            sole.as_ref().is_some_and(|(call, line, reads)| {
                pinned(test, assertion).is_some_and(|pin_lines| {
                    !reads.is_empty()
                        && reads.iter().all(|read| pin_lines.contains(read))
                        && pin_lines.iter().all(|pin| pin > line)
                }) && super::call_identity::boundary_owner_calls_resolve(
                    index, owner, test, call, *line,
                ) && super::activation::assertion_call_separates_threshold_move(view, owner, call)
            })
        })
    })
}

/// Byte offsets of `name` as a whole identifier token in `text`.
fn token_positions<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let ident = |ch: char| ch == '_' || crate::analysis::is_name_letter(ch);
    text.match_indices(name).filter_map(move |(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        (!before.is_some_and(ident) && !after.is_some_and(ident)).then_some(start)
    })
}

/// The test's only mention of `owner`, when it is one line-start
/// `let binding = owner(..);` whose binding is never reassigned or lent
/// mutably: the call text, the call's line and the lines that read the
/// binding.
fn sole_owner_call(test: &TestSummary, owner: &str) -> Option<(String, usize, Vec<usize>)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let mut mentions = token_positions(&masked, owner);
    let (Some(start), None) = (mentions.next(), mentions.next()) else {
        return None;
    };
    let line_start = masked[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = masked[start..]
        .find('\n')
        .map_or(masked.len(), |at| start + at);
    let masked_line = masked.get(line_start..line_end)?;
    let original_line = test.body.get(line_start..line_end)?;
    let binding = let_binding_name(masked_line)?;
    let call = original_line
        .split_once('=')?
        .1
        .trim()
        .strip_suffix(';')?
        .trim();
    if !super::owner_pin::is_bare_owner_call(call, owner) {
        return None;
    }
    // One `let` of the binding and no other write: `got = ..`, `got += ..`
    // or `&mut got` would replace or change the value the pin reads.
    let mut lets = 0;
    let mut reads = Vec::new();
    for at in token_positions(&masked, &binding) {
        let before = masked[..at].trim_end();
        let after = masked[at + binding.len()..].trim_start();
        if before.ends_with("let") || before.ends_with("let mut") {
            lets += 1;
            continue;
        }
        let assigns = after.starts_with('=') && !after.starts_with("==")
            || ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="]
                .iter()
                .any(|operator| after.starts_with(operator));
        if assigns || before.ends_with("&mut") {
            return None;
        }
        reads.push(test.start_line + masked[..at].matches('\n').count());
    }
    let line = test.start_line + masked[..line_start].matches('\n').count();
    (lets == 1).then(|| (call.to_string(), line, reads))
}

/// Token carried in the discriminate summary when a predicate would otherwise
/// read `exposed` without an admitted oracle on the boundary call.
pub(in crate::analysis) const SAME_TEST_PAIRING_MISSING: &str = "same_test_pairing_missing";

pub(in crate::analysis) fn same_test_pairing_missing_summary() -> String {
    format!(
        "Check unconfirmed: no supported assertion that distinguishes the changed behavior is paired with the owner's boundary call ({SAME_TEST_PAIRING_MISSING}); a boundary input and a separate exact assertion do not establish that pairing"
    )
}

/// Activation recomputed from one test alone.
pub(in crate::analysis) type TestActivation<'a> = &'a dyn Fn(&TestSummary) -> ActivationEvidence;

/// The helper chain a wrapper-entry pin pairs through (#6694 / #6672), and
/// activation recomputed from one test alone. The entry path reads only those
/// per-test rows (#6780 review): `ValueFact` carries no source test, so a row
/// from the run-wide activation cannot be told apart from a same-line row of
/// another test in another file.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct WrapperEntryPairing<'a> {
    pub(in crate::analysis) chain: &'a HelperChain,
    pub(in crate::analysis) test_activation: TestActivation<'a>,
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
    let whole_call_of = |subject: &str| {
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
        (whole_call_of(left) && literal(right)) || (whole_call_of(right) && literal(left))
    });
    assertion.text.trim_start().starts_with("assert_eq!")
        && assertion.kind == OracleKind::ExactValue
        && assertion.strength == OracleStrength::Strong
        && whole_call
        && chain_forwards_owner_result(&owner.name, chain)
        && assertion_names_one_entry_call(owner, name, assertion, Some((test, scope)))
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
        let element = admitted_owner_adaptor_tail(owner, index)
            .and_then(|tail| adaptor_element_boundary(probe, tail));
        return related_tests.iter().any(|test| {
            element.as_ref().is_some_and(|element| {
                test_pairs_boundary_element(
                    owner,
                    test,
                    element,
                    assertion_admitted,
                    owner_pinned,
                    helper_loan,
                    index,
                )
            }) || test_pins_a_separating_list(
                probe,
                owner,
                test,
                assertion_admitted,
                owner_pinned,
                index,
            )
        });
    }
    // #6694 / #6672: a private helper reached only through a wrapper pairs
    // on the wrapper call when every hop hands the helper's result to its
    // caller's return; any other chain shape keeps the pairing missing.
    let forwarding_entry = wrapper_entry
        .filter(|entry| chain_forwards_owner_result(&owner.name, entry.chain))
        .and_then(|entry| {
            entry
                .chain
                .hops
                .last()
                .map(|hop| (hop.caller.name.as_str(), entry.test_activation))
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
    forwarding_entry: Option<(&str, TestActivation<'_>)>,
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
    let without_other_calls = |text: &str| {
        super::other_receiver_method::without_other_receiver_calls(index, test, owner, text)
    };
    // Computed at most once per test, and only when the entry path is live.
    let own_rows: std::cell::OnceCell<ActivationEvidence> = std::cell::OnceCell::new();
    // Read once for the whole test: each is a pass over its body, and a long
    // test asks about them again at every assertion.
    let masked_body: std::cell::OnceCell<MaskedBody> = std::cell::OnceCell::new();
    let folded: [std::cell::OnceCell<folded_operand::Bindings>; 2] = Default::default();
    test.assertions.iter().any(|assertion| {
        let boundary_call = boundary_owner_call_at_assertion(assertion, test, owner);
        let site_line = boundary_call.line;
        let operands = pairing_assertion_subject_text(assertion, &owner.name, test);
        if !assertion_admitted(test, assertion)
            || !(assertion_is_discriminating(assertion) || owner_pinned(test, assertion))
            || assert_eq_compares_two_owner_calls(&operands, owner)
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
                loan_pairs_boundary_call(owner, test, &loan, &assertion.text, activation)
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
                }))
                || same_file_helper_routes_boundary_pairing(
                    probe, owner, test, assertion, activation, index,
                );
        }
        // #19523: an asserted operand that folds the call's value to a
        // constant (`over(q) as u32 * 0`) observes no boundary.
        // A call spelled through a path (`crate::over(q)`) is the owner when
        // the shared call identity settles every owner-named call of the
        // assertion and of the test on it.
        let qualified = test.body.contains(&format!("::{}", owner.name))
            && calls_resolve(&operands, assertion.line)
            && calls_resolve(&test.body, test.start_line);
        // Every discarding step is spelled with one of these, so a body
        // without them binds nothing an operand could fold (parse budget).
        let bound = folded[usize::from(qualified)].get_or_init(|| {
            if test.body.contains(['*', '&', '%', '|']) {
                folded_operand::result_bindings(&test.body, &owner.name, qualified, scope)
            } else {
                folded_operand::Bindings::default()
            }
        });
        if compared_assertion_operands(&assertion.text)
            .iter()
            .any(|operand| folded_operand::collapses_owner_call(operand, &owner.name, bound))
        {
            return false;
        }
        let activation_pairs_boundary = single_owner_call_in_assertion(assertion, owner, test)
            && !crate::analysis::extract::line_at_call_budget(test.calls.iter(), site_line)
            && line_owner_call_count(test, site_line, owner) <= 1
            && assertion_activation_marks_boundary_call(
                activation,
                test,
                assertion,
                &boundary_call,
            )
            && owner_call_sites(&boundary_call.text, owner)
                .first()
                .is_some_and(|arguments| {
                    activation_arguments_admit_line_fallback(probe, owner, arguments)
                });
        // #22672: in `(v.over(10), l.over(50))` a call that runs another
        // type's method lends no input to the owner's call beside it.
        let direct_call_pairs = |operands: &str| {
            calls_resolve(operands, assertion.line)
                && pairs_without_other_calls(operands, &without_other_calls, &|operands| {
                    assertion_observes_boundary_owner_call(
                        probe, owner, test, assertion, operands, activation, index,
                    )
                })
        };
        let reads_another_type = || without_other_calls(&operands).is_some();
        (activation_pairs_boundary && !reads_another_type())
            || direct_call_pairs(&operands)
            // Beside it, `run(10)` for `let run = |x| l.over(x);` is the
            // owner's call.
            || (test.body.contains("= |")
                && reads_another_type()
                && super::other_receiver_method::with_closure_calls_written(&operands, &test.body)
                    .is_some_and(|written| direct_call_pairs(&written)))
            || assertion_observes_boundary_local(
                &operands,
                test,
                assertion,
                masked_body.get_or_init(|| MaskedBody::of(test)),
                |place, masked, names| {
                    boundary_bound_locals(
                        probe,
                        owner,
                        test,
                        activation,
                        scope,
                        &calls_resolve,
                        BindingScan {
                            without_other_calls: &without_other_calls,
                            body: masked,
                            names,
                            before: ScanEnd {
                                line: assertion.line,
                                column: place.map(|(column, _)| column),
                                rest_end: place.map(|(_, end)| end),
                                tail_lines: place.map_or(0, |_| {
                                    let span = assertion_physical_span(test, assertion);
                                    span.end().saturating_sub(*span.start())
                                }),
                            },
                        },
                    )
                },
            )
            // The wrapper entry path keeps the strict discriminating-oracle
            // rule: the owner-return pin judges the owner's own call, never
            // a wrapper's.
            || (assertion_is_discriminating(assertion)
                && forwarding_entry.is_some_and(|(entry, test_activation)| {
                    assertion_names_one_entry_call(owner, entry, assertion, Some((test, scope)))
                        && assertion_observes_boundary_entry_call(
                            owner,
                            entry,
                            assertion,
                            own_rows.get_or_init(|| test_activation(test)),
                        )
                }))
    })
}

/// Whether `text` pairs, and still does without the calls in it that run
/// another type's method of the owner's name. The receivers are read only for a
/// text that pairs.
fn pairs_without_other_calls(
    text: &str,
    without_other_calls: &dyn Fn(&str) -> Option<String>,
    pairs: &dyn Fn(&str) -> bool,
) -> bool {
    pairs(text) && without_other_calls(text).is_none_or(|text| pairs(&text))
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
    let subject = assertion_subject(&assertion.text);
    let entry_calls = owner_call_argument_lists(&subject, entry);
    // #6780 review round 2: activation binds the first scalar buried in a
    // compound argument (`order_discount(std::cmp::max(10, 50))`,
    // `order_discount(10 * 2)`), so every entry argument must be a whole
    // literal, identifier or path, as on the owner-call path.
    entry_calls.len() == 1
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
                .is_some_and(|first| first.is_alphabetic() || first == '_')
                && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_')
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

/// #17961: a `return_value` probe whose expression is the whole admitted
/// adaptor tail is re-read as its closure body's `predicate` probe for
/// same-test boundary pairing, when that body is one comparison of the
/// closure binding against a literal boundary. An exact pin on the owner's
/// return runs the closure, but it cannot tell `>` from `>=` unless a
/// pinned call feeds an element on the boundary, so the tail probe must
/// pair exactly as its predicate twin does. Any other tail (an arithmetic
/// closure body, a non-literal boundary, a tail that is not the probe's
/// whole expression) keeps the return-value reading and answers `None`.
pub(in crate::analysis) fn adaptor_tail_return_pairing_probe(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<Probe> {
    if probe.family != ProbeFamily::ReturnValue {
        return None;
    }
    let tail = owner_adaptor_tail(owner)?;
    if !tail.tail_is(&probe.expression) {
        return None;
    }
    let mut view = probe.clone();
    view.family = ProbeFamily::Predicate;
    view.expression = tail.closure_body.clone();
    adaptor_element_boundary(&view, tail).map(|_| view)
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
        let operands = pairing_assertion_subject_text(assertion, &owner.name, test);
        let site_line = owner_call_line_in_assertion(assertion, test, &owner.name);
        if !super::call_identity::boundary_owner_calls_resolve(
            index, owner, test, &operands, site_line,
        ) {
            return false;
        }
        whole_owner_call_operands(test, &operands, owner, true)
            .iter()
            .any(|arguments| {
                arguments_feed_boundary_element(test, None, arguments, &assertion.text, element)
            })
    })
}

/// #21446: whether an admitted assertion of `test` compares one whole owner
/// call at whose elements the two versions of the closure body differ.
fn test_pins_a_separating_list(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    owner_pinned: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    index: &RustIndex,
) -> bool {
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    test.assertions.iter().any(|assertion| {
        if !(test.start_line..=test.end_line).contains(&assertion.line)
            || !assertion_admitted(test, assertion)
            || !(assertion_is_discriminating(assertion) || owner_pinned(test, assertion))
        {
            return false;
        }
        let operands = pairing_assertion_subject_text(assertion, &owner.name, test);
        let site_line = owner_call_line_in_assertion(assertion, test, &owner.name);
        super::call_identity::boundary_owner_calls_resolve(index, owner, test, &operands, site_line)
            && whole_owner_call_operands(test, &operands, owner, true)
                .iter()
                .any(|arguments| {
                    call_separates_the_edit(probe, owner, test, arguments, scope) == Some(true)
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
///
/// `paths_resolve` says that the shared call identity settled every call of
/// the text on the owner, so `app::f(..)` counts too.
fn whole_owner_call_operands(
    test: &TestSummary,
    assertion_text: &str,
    owner: &FunctionSummary,
    paths_resolve: bool,
) -> Vec<Vec<String>> {
    asserted_result_operands(test, assertion_text, owner)
        .iter()
        .filter_map(|operand| {
            let operand = operand.trim();
            let lists = owner_call_argument_lists(operand, &owner.name);
            let [(_, arguments)] = lists.as_slice() else {
                return None;
            };
            // The call identity admits every path to a method, so only a free
            // function is read through one.
            let operand = match operand.split_once(&format!("::{}(", owner.name)) {
                Some((path, _))
                    if paths_resolve
                        && owner.item.container == FunctionContainer::Free
                        && path
                            .chars()
                            .all(|ch| ch.is_alphanumeric() || "_:".contains(ch)) =>
                {
                    operand.get(path.len() + 2..)?
                }
                _ => operand,
            };
            (operand.starts_with(&format!("{}(", owner.name))
                && delimited_contents_at(operand, owner.name.len())
                    .is_some_and(|contents| contents.len() + owner.name.len() + 2 == operand.len()))
            .then(|| arguments.clone())
        })
        .collect()
}

fn asserted_result_operands(
    test: &TestSummary,
    assertion_text: &str,
    owner: &FunctionSummary,
) -> Vec<String> {
    let operands = compared_assertion_operands(assertion_text);
    // An expected side that reaches the owner again compares the owner
    // with itself (`assert_eq!(pos(&[0]), pos(&[0]))`): nothing pairs.
    if assertion_comparison_operands(assertion_text).is_some()
        && operands.iter().all(|operand| {
            super::owner_pin::expected_reaches_owner(test, assertion_text, operand, &owner.name)
        })
    {
        return Vec::new();
    }
    operands
}

/// Every operand the assertion compares, or its `assert!` condition, with no
/// reading of what an operand may hold. A for-bound name may hold the owner's
/// output (it fails closed in `expected_reaches_owner`), which is no reason
/// to skip an operand that folds the owner's value away (#19523).
/// Whether the assertion's compared operands fold the owner's call result to a
/// constant so the oracle does not observe the boundary (#19523, #20914).
fn compared_operands_mask_owner_call(
    test: &TestSummary,
    owner: &FunctionSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> bool {
    let scope = super::argument_fold::FoldScope::of_test(test, index);
    let calls_resolve = |text: &str, line: usize| {
        super::call_identity::boundary_owner_calls_resolve(index, owner, test, text, line)
    };
    let operands = pairing_assertion_subject_text(assertion, &owner.name, test);
    let qualified = test.body.contains(&format!("::{}", owner.name))
        && calls_resolve(&operands, assertion.line)
        && calls_resolve(&test.body, test.start_line);
    let bound = if test.body.contains(['*', '&', '%', '|']) {
        folded_operand::result_bindings(&test.body, &owner.name, qualified, scope)
    } else {
        folded_operand::Bindings::default()
    };
    compared_assertion_operands(&assertion.text)
        .iter()
        .any(|operand| folded_operand::collapses_owner_call(operand, &owner.name, &bound))
}

fn compared_assertion_operands(assertion_text: &str) -> Vec<String> {
    match assertion_comparison_operands(assertion_text) {
        Some(compared) => compared.iter().map(|operand| operand.to_string()).collect(),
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

/// Whether a strong assertion's oracle covers `line`, including continuation
/// lines of a rustfmt-wrapped macro invocation (#19887).
pub(in crate::analysis) fn strong_assertion_covers_line(
    assertion: &OracleFact,
    line: usize,
) -> bool {
    if !matches!(assertion.strength, OracleStrength::Strong) {
        return false;
    }
    if assertion.line == line {
        return true;
    }
    if assertion.text.contains('\n') {
        let last = assertion.line + assertion.text.matches('\n').count();
        return line > assertion.line && line <= last;
    }
    false
}

fn test_body_line_to_file(test: &TestSummary, body_line_index: usize) -> usize {
    test.start_line
        .saturating_add(1)
        .saturating_add(body_line_index)
}

fn file_line_to_test_body_index(test: &TestSummary, file_line: usize) -> usize {
    file_line.saturating_sub(test.start_line).saturating_sub(1)
}

/// Joined test-body lines for one assertion invocation, from its opening line
/// through the balanced macro closer (#19887 review: trailing `//` after `);`
/// must not extend the span).
pub(in crate::analysis) fn physical_assertion_text(
    test: &TestSummary,
    assertion: &OracleFact,
) -> String {
    let span = assertion_physical_span(test, assertion);
    let body_start = file_line_to_test_body_index(test, *span.start());
    let body_end = file_line_to_test_body_index(test, *span.end());
    test.body
        .lines()
        .enumerate()
        .skip(body_start)
        .take(body_end.saturating_sub(body_start).saturating_add(1))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(in crate::analysis) fn assertion_physical_span(
    test: &TestSummary,
    assertion: &OracleFact,
) -> std::ops::RangeInclusive<usize> {
    let start = assertion.line;
    let body_start = file_line_to_test_body_index(test, assertion.line);
    let fragment: String = test
        .body
        .lines()
        .enumerate()
        .skip(body_start)
        .take(40)
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    let Some(end) = macro_invocation_end_file_line(test, body_start, &fragment, assertion) else {
        return start..=start;
    };
    start..=end
}

/// File line of the balanced `)` that closes the assertion macro starting on
/// `assertion.line`, read from masked `fragment` lines beginning at
/// `body_start`.
fn macro_invocation_end_file_line(
    test: &TestSummary,
    body_start: usize,
    fragment: &str,
    assertion: &OracleFact,
) -> Option<usize> {
    if fragment.is_empty() {
        return None;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(fragment);
    let head = assertion
        .text
        .lines()
        .next()
        .unwrap_or(assertion.text.as_str())
        .trim();
    let macro_at = masked.find(head).unwrap_or(0);
    let open = masked[macro_at..]
        .find('(')
        .map(|offset| macro_at + offset)?;
    let close_byte = closing_paren_byte(&masked, open)?;
    let line_offset = fragment[..=close_byte.min(fragment.len().saturating_sub(1))]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    Some(test_body_line_to_file(
        test,
        body_start.saturating_add(line_offset),
    ))
}

fn closing_paren_byte(masked: &str, open_paren: usize) -> Option<usize> {
    if masked.as_bytes().get(open_paren) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in masked
        .char_indices()
        .skip_while(|(idx, _)| *idx < open_paren)
    {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `line` sits on a strong assertion, including continuation lines of
/// a wrapped macro when the stored oracle text is only the opening line
/// (#19887).
pub(in crate::analysis) fn assertion_line_is_strongly_asserted(
    test: &TestSummary,
    assertion: &OracleFact,
    line: usize,
) -> bool {
    strong_assertion_covers_line(assertion, line)
        || (matches!(assertion.strength, OracleStrength::Strong)
            && assertion_physical_span(test, assertion).contains(&line))
}

/// Physical line of the first call of `owner` inside a (possibly wrapped)
/// assertion, when the assertion text holds that call.
fn owner_call_line_in_assertion(assertion: &OracleFact, test: &TestSummary, owner: &str) -> usize {
    let owner_call = format!("{owner}(");
    if let Some(index) = assertion.text.find(&owner_call) {
        return assertion.line + assertion.text[..index].matches('\n').count();
    }
    // A rustfmt-wrapped macro can be stored with only its opening line; the
    // owner call may live on a continuation line of the test body (#19887).
    // Only consider lines inside this assertion's physical span so an
    // unrelated later owner call is never attributed to this assertion.
    let start = file_line_to_test_body_index(test, assertion.line);
    let span = assertion_physical_span(test, assertion);
    for (offset, line) in test.body.lines().enumerate().skip(start).take(24) {
        let file_line = test_body_line_to_file(test, offset);
        if !span.contains(&file_line) {
            break;
        }
        if line.contains(&owner_call) {
            return file_line;
        }
    }
    assertion.line
}

/// The owner call this assertion pairs on: physical line and captured call
/// text from the test body, not the whole assertion macro (#19887).
fn boundary_owner_call_at_assertion(
    assertion: &OracleFact,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> CallFact {
    let site_line = owner_call_line_in_assertion(assertion, test, &owner.name);
    let text = test
        .calls
        .iter()
        .find(|call| call.line == site_line && call.name == owner.name)
        .map(|call| call.text.clone())
        .unwrap_or_else(|| pairing_assertion_subject_text(assertion, &owner.name, test).into());
    CallFact {
        line: site_line,
        name: owner.name.clone(),
        text,
    }
}

/// Operand text for pairing and call identity on one assertion. When the
/// oracle holds the owner call, the assertion's own text is the authority so
/// a rustfmt-wrapped invocation on a continuation line is not lost (#19887).
fn pairing_assertion_subject_text(
    assertion: &OracleFact,
    owner: &str,
    test: &TestSummary,
) -> String {
    let physical = physical_assertion_text(test, assertion);
    if let Some(oracle) = crate::analysis::extract::assertion_oracle_text(&assertion.text) {
        // A stored opening line without the balanced macro closer must read
        // continuation rows from the test body (#19887). A complete same-line
        // invocation (including spaced `band (9)` spellings) is authoritative
        // and must not pick a sibling assertion on the shared row.
        let opening_only = assertion.text.lines().count() == 1
            && !assertion.text.contains(')')
            && physical.len() > assertion.text.len();
        if !opening_only {
            return oracle;
        }
    }
    let owner_call = format!("{owner}(");
    if let Some(oracle) = crate::analysis::extract::assertion_oracle_text(&physical)
        && oracle.contains(&owner_call)
    {
        return oracle;
    }
    crate::analysis::extract::assertion_oracle_text(&physical)
        .unwrap_or_else(|| assertion.text.lines().next().unwrap_or("").to_string())
}

fn single_owner_call_in_assertion(
    assertion: &OracleFact,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let pairing_text = pairing_assertion_subject_text(assertion, &owner.name, test);
    owner_call_sites(&pairing_text, owner).len() == 1
        && free_owner_calls_in_text(&pairing_text, owner) == 1
}

/// `assert_eq!(owner(..), owner(..))` without a literal/identifier discriminant
/// on the owner's result is not an owner-return pin (#19887).
fn assert_eq_compares_two_owner_calls(operands: &str, owner: &FunctionSummary) -> bool {
    let Some((left, right)) = super::activation::assert_eq_operands(operands) else {
        return false;
    };
    let owner_call = format!("{}(", owner.name);
    let operand_is_sole_owner_call = |operand: &str| {
        let operand = operand.trim();
        operand.starts_with(&owner_call)
            && owner_call_sites(operand, owner).len() == 1
            && free_owner_calls_in_text(operand, owner) == 1
    };
    operand_is_sole_owner_call(&left) && operand_is_sole_owner_call(&right)
}

fn activation_fact_line_pairs_call(fact_line: usize, call: &CallFact) -> bool {
    if fact_line == call.line {
        return true;
    }
    if call.text.contains('\n') {
        let last = call.line + call.text.matches('\n').count();
        return fact_line > call.line && fact_line <= last;
    }
    false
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
    let lists = if (owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
        && (line_owner_call_count(test, assertion.line, owner) > 1
            || free_owner_calls_in_text(&subject, owner) > 1))
        || repeats_method_call(test, assertion.line, &subject, owner)
    {
        observed_free_owner_call_sites(&subject, owner, index)
    } else {
        owner_call_sites(&subject, owner)
    };
    let separated = lists
        .iter()
        .map(|arguments| call_separates_the_edit(probe, owner, test, arguments, scope))
        .collect::<Vec<_>>();
    if separated.contains(&Some(true)) {
        return true;
    }
    // No call passes a value at which the versions differ, so the value at the
    // boundary that the readings below look for shows nothing.
    if !separated.is_empty() && separated.iter().all(|answer| *answer == Some(false)) {
        return false;
    }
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
    // #17810: a zero-argument method owner (`ByteSize::b(0).is_zero()`) has no
    // argument to read; its boundary arrives in the receiver. Only a row the
    // receiver-constructor reader produced for this assertion's own line
    // pairs, and only for the one owner call the assertion names.
    let boundary_call = boundary_owner_call_at_assertion(assertion, test, owner);
    let site_line = boundary_call.line;
    // #22672: the caller settled every owner-named call of a method's assertion,
    // so one call list is that method's one call.
    let one_owner_call = if owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
    {
        single_owner_call_in_assertion(assertion, owner, test)
    } else {
        lists.len() == 1
            && compared_assertion_operands(&assertion.text)
                .iter()
                .filter(|operand| !owner_call_sites(operand, owner).is_empty())
                .map(|operand| is_whole_call_of(operand, &owner.name))
                .eq([true])
    };
    let line_activation_fallback = one_owner_call
        && !crate::analysis::extract::line_at_call_budget(test.calls.iter(), site_line)
        && line_owner_call_count(test, site_line, owner) <= 1
        && assertion_activation_marks_boundary_call(activation, test, assertion, &boundary_call);
    // #20375: an owner that compares the field with a parameter has arguments;
    // the reader has already set them against the stored value.
    let receiver_boundary = lists.len() == 1
        && owner_call_sites(&assertion.text, owner).len() == 1
        && !crate::analysis::extract::line_at_call_budget(test.calls.iter(), site_line)
        && line_owner_call_count(test, site_line, owner) <= 1
        && activation.observed_values.iter().any(|fact| {
            activation_fact_line_pairs_call(
                fact.line,
                &CallFact {
                    line: assertion.line,
                    name: owner.name.clone(),
                    text: assertion.text.clone().into(),
                },
            ) && fact.file.as_deref().is_none_or(|file| file == test.file)
                && fact.value.contains(" == ")
                && fact
                    .text
                    .rsplit_once(super::activation::RECEIVER_CONSTRUCTOR_MARKER)
                    .is_some_and(|(_, stored)| {
                        !stored.is_empty() && stored.chars().all(|ch| ch.is_ascii_digit())
                    })
                && activation_fact_text_pairs_call(fact.text.as_str(), assertion.text.as_str())
        });
    if receiver_boundary {
        return true;
    }
    if lists.len() == 1
        && line_activation_fallback
        && owner_call_arguments_admit_activation_fallback(probe, owner, &lists[0])
    {
        return true;
    }
    // #19887: wrapped assertions can fail argument-list extraction on the
    // compared operands even when activation already keyed the boundary row
    // to the owner call's physical line.
    lists.is_empty()
        && line_activation_fallback
        && owner_call_sites(&boundary_call.text, owner)
            .first()
            .is_some_and(|arguments| {
                activation_arguments_admit_line_fallback(probe, owner, arguments)
            })
}

fn activation_arguments_admit_line_fallback(
    probe: &Probe,
    owner: &FunctionSummary,
    arguments: &[String],
) -> bool {
    if arguments.is_empty()
        || arguments
            .iter()
            .any(|argument| argument_is_computed_activation_shape(argument))
    {
        return false;
    }
    if owner_call_arguments_admit_activation_fallback(probe, owner, arguments) {
        return true;
    }
    // Wrapped calls can carry non-boundary trailing parameters (`&mut out`)
    // that must not block line-level fallback for the first argument (#19887).
    arguments.first().is_some_and(|argument| {
        argument_is_activation_fallback_shape(argument)
            && owner_call_arguments_admit_activation_fallback(
                probe,
                owner,
                std::slice::from_ref(argument),
            )
    })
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

/// Whether the assertion's subject or its line calls the changed method again
/// on the same receiver (#22962), so each call is an input of its own.
fn repeats_method_call(
    test: &TestSummary,
    line: usize,
    subject: &str,
    owner: &FunctionSummary,
) -> bool {
    let repeats =
        |text: &str| !super::activation::further_method_call_rows(text, &owner.name).is_empty();
    owner.impl_context != crate::analysis::facts::FunctionImplContext::Free
        && (repeats(subject)
            || test
                .body_calls()
                .any(|call| call.line == line && call.name == owner.name && repeats(&call.text)))
}

/// Directly observed owner returns in a multi-occurrence assertion.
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
    let mut pending = vec![value];
    let mut calls = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            ast::Expr::ParenExpr(inner) => pending.extend(inner.expr()),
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
            ast::Expr::MethodCallExpr(call)
                if owner.impl_context != crate::analysis::facts::FunctionImplContext::Free
                    && call
                        .name_ref()
                        .is_some_and(|name| name.text() == owner.name.as_str()) =>
            {
                if let Some(arguments) = call.arg_list() {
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

pub(super) fn line_owner_call_count(
    test: &TestSummary,
    line: usize,
    owner: &FunctionSummary,
) -> usize {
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

/// Where the pairing scan stops.
#[derive(Clone, Copy)]
struct ScanEnd {
    /// The line of the observation, the last one read.
    line: usize,
    /// The column of the observation on that line, when known. Blocks are
    /// followed up to it only.
    column: Option<usize>,
    /// Where on that line the observation's own text ends, when its writes
    /// are read too, at the depth of the observation: an assertion's
    /// operands can write the local (`assert_eq!({ got = false; got },
    /// false)`). Text after it runs after the observation and is not read. A
    /// helper call stops at the call.
    rest_end: Option<usize>,
    /// #20227: how many lines the observation's own text continues below
    /// its first. Their writes are read like `rest_end`'s, at the depth of
    /// the observation: `assert_eq!(` over several lines can still hold
    /// `{ got = true; got }`.
    tail_lines: usize,
}

/// #20144: the column at which the assertion starts on its line, so code
/// sharing the line is read on the right side of the observation: a block
/// closed before the assertion is closed, one closed after it is not.
///
/// `Some(Some((column, end)))` when the place is settled: the first line of
/// the assertion's text stands there as code, once on the line, or, for an
/// assertion that continues on later lines, at the end of the line. `end`
/// is where that text ends on the line.
/// `Some(None)` when the text is not found on the line that way (a
/// synthesized oracle, say): the scan then does not follow braces after the
/// line's first code character. `None` when the text stands on the line more
/// than once: which occurrence is this assertion is not known, and it pairs
/// with no local.
fn assertion_column(
    test: &TestSummary,
    assertion: &OracleFact,
    masked: &MaskedBody,
) -> Option<Option<(usize, usize)>> {
    let offset = assertion.line.checked_sub(test.start_line)?;
    let Some(line) = test.body.lines().nth(offset) else {
        return Some(None);
    };
    let text = assertion.text.trim();
    let Some(first) = text
        .lines()
        .next()
        .map(str::trim)
        .filter(|first| !first.is_empty())
    else {
        return Some(None);
    };
    let masked_line = masked.text.lines().nth(offset).unwrap_or(line);
    let ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    // Occurrences that are code: not inside a comment or string, and not the
    // tail of a longer name (`debug_assert_eq!(`).
    let places: Vec<usize> = line
        .match_indices(first)
        .map(|(at, _)| at)
        .filter(|at| {
            let code =
                masked_line.get(*at..).and_then(|rest| rest.chars().next()) == first.chars().next();
            let joined = line
                .get(..*at)
                .and_then(|before| before.chars().next_back())
                .is_some_and(ident);
            code && !joined
        })
        .collect();
    if text.contains('\n') {
        // The assertion continues below, so its first line ends this one.
        let ending: Vec<usize> = places
            .into_iter()
            .filter(|at| {
                line.get(at + first.len()..)
                    .is_some_and(|rest| rest.trim().is_empty())
            })
            .collect();
        return Some(ending.first().map(|at| (*at, line.len())));
    }
    match places.as_slice() {
        [] => Some(None),
        [at] => Some(Some((*at, at + first.len()))),
        _ => None,
    }
}

/// Whether the asserted operands name a local that holds a boundary call's
/// result at the assertion. `boundary_locals` reads the bindings of the names
/// it is given.
fn assertion_observes_boundary_local(
    operands: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    masked: &MaskedBody,
    boundary_locals: impl FnOnce(
        Option<(usize, usize)>,
        &MaskedBody,
        &std::collections::BTreeSet<&str>,
    ) -> Vec<String>,
) -> bool {
    // A binding named only in a comment or string is not observed.
    let operands = crate::analysis::extract::mask_comments_and_strings(operands);
    let mut names = identifier_words(&operands);
    names.retain(|name| masked.bound.contains(*name));
    if names.is_empty() {
        return false;
    }
    // An assertion whose text stands twice on its line pairs with no local.
    assertion_column(test, assertion, masked)
        .is_some_and(|place| !boundary_locals(place, masked, &names).is_empty())
}

/// The ASCII identifier words of `text`, the unit [`contains_ident`] finds.
fn identifier_words(text: &str) -> std::collections::BTreeSet<&str> {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
        .collect()
}

/// A test body with its comments and strings masked, and the names its
/// line-start `let`s bind.
struct MaskedBody {
    text: String,
    bound: std::collections::BTreeSet<String>,
    mutable: std::collections::BTreeSet<String>,
}

/// Which bindings [`boundary_bound_locals`] follows, and to where.
struct BindingScan<'a> {
    body: &'a MaskedBody,
    names: &'a std::collections::BTreeSet<&'a str>,
    before: ScanEnd,
    /// The text without the calls that run another type's method.
    without_other_calls: &'a dyn Fn(&str) -> Option<String>,
}

impl MaskedBody {
    fn of(test: &TestSummary) -> Self {
        let text = crate::analysis::extract::mask_comments_and_strings(&test.body);
        let bound = test
            .body
            .lines()
            .filter_map(|line| let_binding_name(line).or_else(|| deferred_let_name(line)))
            .collect();
        let mutable = mutable_let_names(&text);
        Self {
            text,
            bound,
            mutable,
        }
    }
}

fn boundary_bound_locals(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    activation: &ActivationEvidence,
    scope: super::argument_fold::FoldScope<'_>,
    calls_resolve: &dyn Fn(&str, usize) -> bool,
    scan: BindingScan<'_>,
) -> Vec<String> {
    let BindingScan {
        body: masked,
        names,
        before,
        without_other_calls,
    } = scan;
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
    // Only the bindings of `names` are followed: no other binding changes
    // what they hold, and a long test binds far more than one assertion reads.
    let masked_lines: Vec<&str> = masked.text.lines().collect();
    let mutable = &masked.mutable;
    let mut last: Vec<(String, u32, bool)> = Vec::new();
    let mut depth = 0u32;
    let mut pending = String::new();
    // #20227: names bound by a form the `let name = ..` reader does not see
    // (a pattern `let`, a `for` or `if let` pattern, a closure parameter),
    // with the depth they are in scope from. They only hide: a name hidden
    // at the observation pairs with no boundary binding, and nothing else
    // in the scan reads this table.
    let mut hidden = binder_scope::Hidden::default();
    // The names of `let got;`, with their depth. Such a local is written once
    // on each path, so `got = gate(10);` in the same block binds it.
    let mut deferred: Vec<(String, u32)> = Vec::new();
    // Parentheses the observation's own text has open at the end of a line:
    // its later lines are read up to the one that closes it.
    let mut tail_open = 0i32;
    // Braces it has open there. Only a write inside one of its blocks is
    // read: `got = got` at the top is a named format argument.
    let mut tail_braces = 0i32;
    let mut tail_pending = String::new();
    for (offset, original_line) in test.body.lines().enumerate() {
        let line_number = test.start_line + offset;
        if line_number > before.line + before.tail_lines {
            break;
        }
        let masked_line = masked_lines.get(offset).copied().unwrap_or(original_line);
        if line_number > before.line {
            // A later line of the observation's own text: its writes count,
            // its braces and bindings do not.
            // Read apart from `pending`: what the first line left there
            // is still read at the end of the scan, as before.
            for ch in masked_line.chars() {
                if tail_open <= 0 {
                    break;
                }
                match ch {
                    '(' | '[' => tail_open += 1,
                    ')' | ']' => tail_open -= 1,
                    '{' => tail_braces += 1,
                    '}' | ';' if tail_braces > 0 => {
                        // A statement of one of its blocks, or a block's
                        // last write without a `;`.
                        void_mutated_bound_names(&tail_pending, depth, &mut last, mutable);
                        tail_pending.clear();
                        if ch == '}' {
                            tail_braces -= 1;
                        }
                        continue;
                    }
                    '}' => tail_braces -= 1,
                    _ => {}
                }
                if tail_braces > 0 {
                    tail_pending.push(ch);
                } else {
                    tail_pending.clear();
                }
            }
            tail_pending.push('\n');
            continue;
        }
        deferred.extend(deferred_let_name(masked_line).map(|name| (name, depth)));
        let binds_deferred = line_number != before.line
            && deferred.iter().any(|(name, at)| {
                *at == depth
                    && masked_line
                        .trim_start()
                        .strip_prefix(name.as_str())
                        .is_some_and(|rest| {
                            let rest = rest.trim_start();
                            rest.starts_with('=') && !rest.starts_with("==")
                        })
            });
        let as_let = binds_deferred
            .then(|| [original_line, masked_line].map(|line| format!("let {}", line.trim_start())));
        let (original_line, masked_line) = match &as_let {
            Some([original, masked]) => (original.as_str(), masked.as_str()),
            None => (original_line, masked_line),
        };
        // A helper may share its line with an earlier reassignment or a
        // later shadow. Stop at the actual call, keeping only its prefix.
        let (original_line, masked_line, rest) = match before.column {
            Some(column) if line_number == before.line => (
                original_line.get(..column).unwrap_or(original_line),
                masked_line.get(..column).unwrap_or(masked_line),
                before
                    .rest_end
                    .and_then(|end| masked_line.get(column..end.min(masked_line.len())))
                    .unwrap_or(""),
            ),
            _ => (original_line, masked_line, ""),
        };
        let bound = let_binding_name(masked_line).and_then(|_| let_binding_name(original_line));
        if let Some(name) = bound.as_deref().filter(|name| names.contains(name)) {
            // Only this binding's initializer supplies its result. An
            // unrelated sibling call later on the same physical line must
            // not defeat an otherwise established owner boundary binding.
            // Identity and activation must read the same balanced span: a
            // semicolon inside a block or array is not its statement end.
            let statement_end = crate::analysis::value_resolution::top_level_semicolon(masked_line)
                .unwrap_or(original_line.len());
            let binding = original_line.get(..statement_end).unwrap_or(original_line);
            let is_boundary = pairs_without_other_calls(binding, without_other_calls, &|binding| {
                let call = CallFact {
                    line: line_number,
                    name: owner.name.clone(),
                    text: binding.trim().to_string().into(),
                };
                bound_result::boundary_call(binding, owner, &test.body).is_some_and(|result| {
                    calls_resolve(&result.text, line_number)
                        && owner_call_activates_boundary(
                            probe, owner, test, &call, activation, scope, &result,
                        )
                })
            });
            // A plain `let` of the name is the binding in force again.
            hidden.rebound(name, depth);
            if let Some(existing) = last
                .iter_mut()
                .find(|(tracked, bind_depth, _)| tracked == name && *bind_depth == depth)
            {
                existing.2 = is_boundary;
            } else {
                last.push((name.to_string(), depth, is_boundary));
            }
        }
        // #20144: walk the line by character. A `;` ends a statement at the
        // depth it sits at, and a `}` ends its block there and then, so a
        // local of an inner block is gone before code that shares the
        // closing line (`} else {`, `} got = true;`) is read. The line of
        // the observation is cut at the observation's column when that is
        // known. When it is not, braces after the first code character are
        // not followed: `assert_eq!(got, true); }` observes inside the block.
        let observing_line = line_number == before.line && before.column.is_none();
        let mut seen_code = false;
        let binders = binder_scope::binders(masked_line, &masked.text);
        for (at, ch) in masked_line.char_indices() {
            let follow = !(observing_line && seen_code);
            hidden.read(&binders, at, ch, depth);
            match ch {
                '{' if follow => depth = depth.saturating_add(1),
                '}' if follow => {
                    // A block's tail expression ends at its brace: a last
                    // write without a `;` (`got = 0 }`) lands inside it.
                    void_mutated_bound_names(&pending, depth, &mut last, mutable);
                    pending.clear();
                    depth = depth.saturating_sub(1);
                    last.retain(|(_, bind_depth, _)| *bind_depth <= depth);
                    deferred.retain(|(_, declared)| *declared <= depth);
                    hidden.leave(depth);
                }
                ';' => {
                    void_mutated_bound_names(&pending, depth, &mut last, mutable);
                    pending.clear();
                    seen_code = true;
                    continue;
                }
                '{' | '}' => {}
                other if !other.is_whitespace() => seen_code = true,
                _ => {}
            }
            pending.push(ch);
        }
        // The observation's own text on its line: its writes are read at
        // the observation's depth, and its braces are not followed.
        if line_number == before.line && before.tail_lines > 0 {
            let count = |open: char, close: char| {
                rest.chars().fold(0, |held, ch| match ch {
                    ch if ch == open => held + 1,
                    ch if ch == close => held - 1,
                    _ => held,
                })
            };
            // A binding made in the assertion's own text is not read, so a
            // write there may land on it and not on the outer local: when a
            // later line binds, calls a macro or writes a field, the later
            // lines are left unread, as before.
            let binds_below = masked_lines
                .iter()
                .skip(offset + 1)
                .take(before.tail_lines)
                .any(|line| !binder_scope::tail_is_plain(line));
            if !binds_below {
                tail_open = count('(', ')') + count('[', ']');
                tail_braces = count('{', '}');
            }
        }
        let mut segments = rest.split(';').peekable();
        while let Some(segment) = segments.next() {
            pending.push_str(segment);
            if segments.peek().is_some() {
                void_mutated_bound_names(&pending, depth, &mut last, mutable);
                pending.clear();
            }
        }
        pending.push('\n');
    }
    if !pending.trim().is_empty() {
        void_mutated_bound_names(&pending, depth, &mut last, mutable);
    }
    let mut visible = visible_boundary_bindings(&last, depth);
    visible.retain(|name| !hidden.hides(name, depth));
    visible
}

/// Names of boundary bindings visible at `depth` after the scan.
fn visible_boundary_bindings(last: &[(String, u32, bool)], depth: u32) -> Vec<String> {
    let mut deepest: std::collections::BTreeMap<String, (u32, bool)> =
        std::collections::BTreeMap::new();
    for (name, bind_depth, is_boundary) in last {
        if *bind_depth > depth {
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

/// Take the boundary mark off bindings that this `;` statement reassigns,
/// mutably borrows or overwrites. The defining `let name = ...` line is an
/// assignment of the boundary result, not a later mutation, so it is skipped
/// for that name. The written binding stays in scope (#20144): it still
/// hides an outer binding of the same name, so an assertion on an
/// overwritten inner local does not pair with the outer boundary call.
fn void_mutated_bound_names(
    statement: &str,
    depth: u32,
    last: &mut [(String, u32, bool)],
    mutable: &std::collections::BTreeSet<String>,
) {
    let defining = statement.lines().find_map(let_binding_name);
    let mut mutated: Vec<String> = Vec::new();
    for (tracked, _, _) in last.iter() {
        if defining.as_deref() == Some(tracked.as_str())
            || mutated.iter().any(|seen| seen == tracked)
        {
            continue;
        }
        if segment_mutates_bound_name(statement, tracked)
            || place_pattern_assigns_bound_name(statement, tracked)
            || (mutable.contains(tracked) && statement_replaces_through_method(statement, tracked))
        {
            mutated.push(tracked.clone());
        }
    }
    for name in mutated {
        // The binding the write lands on: the deepest one in scope.
        let Some(target_depth) = last
            .iter()
            .filter(|(tracked, bind_depth, _)| tracked == &name && *bind_depth <= depth)
            .map(|(_, bind_depth, _)| *bind_depth)
            .max()
        else {
            continue;
        };
        for (tracked, bind_depth, is_boundary) in last.iter_mut() {
            if tracked == &name && *bind_depth == target_depth {
                *is_boundary = false;
            }
        }
    }
}

/// The names some `let mut name` of the masked body declares.
fn mutable_let_names(masked: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut rest = masked;
    while let Some(at) = find_ident_at(rest, "let") {
        rest = &rest[at + 3..];
        let after = rest.trim_start();
        let Some(after_mut) = after.strip_prefix("mut") else {
            continue;
        };
        if !after_mut.starts_with(char::is_whitespace) {
            continue;
        }
        let name: String = after_mut
            .trim_start()
            .chars()
            .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '#')
            .collect();
        if !name.is_empty() {
            names.insert(name.trim_start_matches("r#").to_string());
        }
    }
    names
}

/// The part of a masked `;` segment that is the last statement it holds:
/// what follows the last brace, so a block opener or an earlier block does
/// not count as part of the statement.
fn last_statement(segment: &str) -> &str {
    segment
        .rfind(['{', '}'])
        .map_or(segment, |at| &segment[at + 1..])
        .trim()
}

/// #20121: whether the masked `;` segment is a statement that starts with
/// `name.clone_from(..)` whose argument does not mention `name`
/// (`got.clone_from(&true)`). On a `let mut` local the call leaves a value
/// that no longer depends on what the owner returned;
/// `got.clone_from(&got.clone())` keeps it. Every other method call is read
/// past, whatever it does: most keep the value or derive from it
/// (`got.sort()`, `got.pop()`, `got.validate()`), and without receiver
/// resolution a wider reading costs discriminating tests their pairing.
fn statement_replaces_through_method(segment: &str, name: &str) -> bool {
    let statement = last_statement(segment);
    let Some(rest) = statement.strip_prefix(name) else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('.') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("clone_from") else {
        return false;
    };
    let argument = rest.trim_start();
    argument.starts_with('(') && !contains_ident(argument, name)
}

/// #20121: whether the masked `;` segment is a destructuring assignment that
/// writes `name`: its left side is a tuple or slice pattern, parenthesised or
/// bracketed, whose elements are plain names or `_`, possibly nested, and
/// `name` is one of them (`(got, _) = (true, 0)`, `[got, _] = pair`). A
/// `let` is a binding, not an assignment. A left side with a call, an index,
/// a field, a deref or a struct pattern is not read here: `table[got] = 1`
/// and `(rows[got], n) = ..` only read the name. A right side that mentions
/// `name` is not read either.
fn place_pattern_assigns_bound_name(segment: &str, name: &str) -> bool {
    let statement = last_statement(segment);
    if find_ident_at(statement, "let") == Some(0) {
        return false;
    }
    let bytes = statement.as_bytes();
    let Some(equals) = (0..bytes.len()).find(|&at| {
        bytes.get(at) == Some(&b'=')
            && bytes
                .get(at + 1)
                .is_none_or(|next| !matches!(next, b'=' | b'>'))
            && at
                .checked_sub(1)
                .and_then(|before| bytes.get(before))
                .is_none_or(|before| {
                    !matches!(
                        before,
                        b'=' | b'!'
                            | b'<'
                            | b'>'
                            | b'+'
                            | b'-'
                            | b'*'
                            | b'/'
                            | b'%'
                            | b'&'
                            | b'|'
                            | b'^'
                    )
                })
    }) else {
        return false;
    };
    let left = statement.get(..equals).unwrap_or("").trim();
    if !(left.starts_with('(') || left.starts_with('[')) {
        return false;
    }
    // Names, `_`, commas and the grouping brackets only, and no name sits
    // directly before an opening bracket (a call or an index).
    let mut previous_is_name = false;
    for ch in left.chars() {
        let is_name = crate::analysis::is_name_letter(ch) || ch == '_';
        if !(is_name || ch.is_whitespace() || matches!(ch, ',' | '(' | ')' | '[' | ']')) {
            return false;
        }
        if matches!(ch, '(' | '[') && previous_is_name {
            return false;
        }
        if !ch.is_whitespace() {
            previous_is_name = is_name;
        }
    }
    // A right side that mentions the name (`(got, n) = (got.clone(), 1)`,
    // a swap) may keep the owner's value; it is read past, as the
    // `clone_from` argument is.
    let right = statement.get(equals + 1..).unwrap_or("");
    contains_ident(left, name) && !contains_ident(right, name)
}

fn let_binding_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("let")?;
    if rest
        .chars()
        .next()
        .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let name: String = rest
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .collect();
    if name.is_empty() || name == "_" || name.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    let after = rest.get(name.len()..)?.trim_start();
    let (before_eq, _) = after.split_once('=')?;
    let before_eq = before_eq.trim();
    (before_eq.is_empty() || before_eq.starts_with(':')).then_some(name)
}

/// The name of a line that only declares a local that is bound later
/// (`let got;`, `let got: u32;`). A `mut` one can be written again.
fn deferred_let_name(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("let ")?.strip_suffix(';')?;
    let (name, ascribed) = match rest.split_once(':') {
        Some((name, ascribed)) => (name.trim(), ascribed),
        None => (rest.trim(), ""),
    };
    let plain = name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (plain && name != "_" && !ascribed.contains([';', '='])).then(|| name.to_string())
}

/// Whether `operand` is one call of `name` and nothing around it:
/// `limits.over(LIMIT)` or `Limits::over(LIMIT)`, not `limits.over(LIMIT) || on`.
fn is_whole_call_of(operand: &str, name: &str) -> bool {
    match crate::analysis::syntax::parse_clean_expression(operand) {
        Some(ast::Expr::MethodCallExpr(call)) => {
            call.name_ref().is_some_and(|called| called.text() == name)
        }
        Some(ast::Expr::CallExpr(call)) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(path))
                if path.path().and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|called| called.text() == name))
        }
        _ => false,
    }
}

/// The values a compared operand can hold: the number of the constant it names
/// (`Self::LIMIT`, `LIMIT - 1`, #22672), else its literals.
fn boundary_literals(
    operand: &str,
    owner: &FunctionSummary,
    scope: super::argument_fold::FoldScope<'_>,
) -> Vec<String> {
    scope
        .index
        .and_then(|index| super::activation::constant_operand_literal(operand, owner, index))
        .map_or_else(|| extract_literals(operand), |value| vec![value])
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
        .is_some_and(|byte| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_')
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
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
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

/// A same-file assertion helper credited onto the test pairs only when its
/// admitted assertion observes an argument whose call activates the boundary
/// (`#15777`). The observation mapping matches test-helper credit in
/// [`compared_helper_arguments`]: a discarded closure result or an oracle on
/// the helper parameter alone does not count.
fn same_file_helper_routes_boundary_pairing(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &OracleFact,
    activation: &ActivationEvidence,
    index: &RustIndex,
) -> bool {
    crate::analysis::rust_index::find_owner_function(index, &test.file, assertion.line).is_some_and(
        |helper| {
            test_helper_call_arguments(test, &helper.name, index)
                .into_iter()
                .any(|(call, arguments)| {
                    compared_helper_arguments(helper, assertion, &arguments)
                        .into_iter()
                        .any(|arg| {
                            helper_argument_is_boundary_call(
                                probe, owner, test, arg, &call, activation, index,
                            )
                        })
                })
        },
    )
}

/// Whether `pattern` is one plain literal: a string or char literal with no
/// escape or inner quote, or a decimal integer. Anything else withholds.
fn pairing_plain_literal(pattern: &str) -> bool {
    let pattern = pattern.trim();
    let is_string = pattern
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .is_some_and(|inner| !inner.contains(['"', '\\']));
    let is_char = pattern
        .strip_prefix('\'')
        .and_then(|inner| inner.strip_suffix('\''))
        .is_some_and(|inner| !inner.is_empty() && !inner.contains(['\'', '\\']));
    let is_integer = {
        let digits = pattern.strip_prefix('-').unwrap_or(pattern);
        !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
    };
    is_string || is_char || is_integer
}

/// Project this exact helper assertion back to the argument it reads. The
/// helper body is the equality alone, optionally preceded by a single
/// binding of a callback's result. Neither a discarded argument nor an
/// oracle comparing two copies of the same value establishes a pairing.
fn compared_helper_arguments<'arg>(
    helper: &FunctionSummary,
    oracle: &OracleFact,
    arguments: &'arg [String],
) -> Vec<&'arg str> {
    let parameters = function_parameters(helper);
    let Some(operands) = assertion_comparison_operands(&oracle.text)
        .map(|[left, right]| [left.trim().to_string(), right.trim().to_string()])
    else {
        return Vec::new();
    };
    if operands[0] == operands[1] {
        return Vec::new();
    }
    let equality = oracle.text.trim().trim_end_matches(';').trim();
    if !equality.starts_with("assert_eq!") {
        return Vec::new();
    }
    let Some(prefix) = helper
        .body
        .split_once('{')
        .and_then(|(_, body)| body.trim_end().strip_suffix('}'))
        .and_then(|body| {
            body.trim()
                .trim_end_matches(';')
                .trim_end()
                .strip_suffix(equality)
        })
        .map(str::trim)
    else {
        return Vec::new();
    };
    let mut routed = Vec::new();
    for side in [0, 1] {
        let position = |name: &str| parameters.iter().position(|param| param == name);
        let expected = position(&operands[1 - side])
            .and_then(|at| arguments.get(at))
            .map_or(operands[1 - side].as_str(), String::as_str);
        if !matches!(expected.trim(), "true" | "false") && !pairing_plain_literal(expected) {
            continue;
        }
        let subject = operands[side].as_str();
        if prefix.is_empty() {
            if let Some(at) = position(subject)
                && let Some(actual) = arguments.get(at)
            {
                let actual = actual.trim();
                if !actual.starts_with("||") {
                    routed.push(actual);
                }
            }
            continue;
        }
        let Some((binding, value)) = prefix
            .strip_prefix("let ")
            .and_then(|rest| rest.strip_suffix(';'))
            .and_then(|rest| rest.split_once('='))
        else {
            continue;
        };
        if binding.trim() != subject {
            continue;
        }
        let Some(callback) = value.trim().strip_suffix("()").map(str::trim) else {
            continue;
        };
        let Some(at) = position(callback) else {
            continue;
        };
        let Some(actual) = arguments.get(at) else {
            continue;
        };
        let actual = actual.trim();
        if actual.starts_with("||") {
            routed.push(actual);
        }
    }
    routed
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
            BindingScan {
                without_other_calls: &|text| {
                    super::other_receiver_method::without_other_receiver_calls(
                        index, test, owner, text,
                    )
                },
                body: &MaskedBody::of(test),
                names: &std::collections::BTreeSet::from([expression]),
                before: ScanEnd {
                    line,
                    column: Some(column),
                    rest_end: None,
                    tail_lines: 0,
                },
            },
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

/// Whether `condition` of `owner` is evaluated at a call's arguments. A
/// comparison of two plain operands is read by its boundary instead. One with
/// several parts, on a field or method, that computes, or on the element of a
/// loop or a chain is not:
/// the operands of its first comparison may belong to an unchanged part, or
/// be no parameter.
pub(super) fn is_read_as_a_whole(owner: &FunctionSummary, condition: &str) -> bool {
    ["&&", "||", ".", "*", "%", "/", "+", "-"]
        .iter()
        .any(|part| condition.contains(part))
        || owner.body.contains("for ")
        || owner.body.contains("iter()")
}

/// The old and the new text of the condition that `probe` is about. `None` for
/// new code, and for a changed `let` that is probed at the condition which
/// reads it: there `before` is the old initializer (`n - 5` of `let d = n - 5;`
/// at `if d > limit`), which never stood in the condition's place.
pub(in crate::analysis) fn condition_edit(probe: &Probe) -> Option<(&str, &str)> {
    let before = probe.before.as_deref()?.trim();
    let now = probe.expression.trim();
    let holds_it = |after: &str| after.contains(now) || now.contains(after.trim());
    probe
        .after
        .as_deref()
        .is_none_or(holds_it)
        .then_some((before, now))
}

/// Whether the old and the new condition of `probe` answer differently for
/// `arguments`. A condition with several parts, or on a field or method of a
/// parameter, is read this way whichever part the edit touched. The operands
/// of its first comparison alone may belong to an unchanged part. `None` when
/// it is not read this way or not read at all.
fn call_separates_the_edit(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    arguments: &[String],
    scope: super::argument_fold::FoldScope<'_>,
) -> Option<bool> {
    let edit = condition_edit(probe)?;
    [edit.0, edit.1]
        .iter()
        .any(|condition| is_read_as_a_whole(owner, condition))
        .then(|| {
            crate::analysis::test_grip_evidence::condition_edit_separates_at(
                owner,
                edit,
                test,
                arguments,
                scope.index,
                &|name| scope.owner_constant(owner, name),
            )
        })
        .flatten()
}

fn argument_list_activates_boundary(
    probe: &Probe,
    owner: &FunctionSummary,
    test: &TestSummary,
    arguments: &[String],
    scope: super::argument_fold::FoldScope<'_>,
) -> bool {
    if let Some(separated) = call_separates_the_edit(probe, owner, test, arguments, scope) {
        return separated;
    }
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
                crate::analysis::syntax::constant_table_column(
                    &test.body,
                    crate::analysis::syntax::dereferenced_identifier(argument),
                )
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
        let right_literals = boundary_literals(&right, owner, scope);
        return values_overlap(
            arg_values.get(left_index).map(Vec::as_slice).unwrap_or(&[]),
            &right_literals,
        );
    }
    if let Some(right_index) = right_index {
        let left_literals = boundary_literals(&left, owner, scope);
        return values_overlap(
            arg_values
                .get(right_index)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            &left_literals,
        );
    }
    // #16114: `p.age >= 18` called as `adult(&P { age: 18, .. })` reaches
    // the boundary through the record literal's own `age` initializer, when
    // the owner reads `p` only through named fields (the activation reading
    // of #17961). Any other operand shape pairs nothing here.
    if let Some((parameter, field)) = left.split_once('.')
        && let Some(index) = parameter_index(&parameters, parameter)
        && !field.is_empty()
        && field
            .chars()
            .all(|ch| ch == '_' || crate::analysis::name_letter::is_settled_name_letter(ch))
        && let Some(argument) = arguments.get(index)
        && let Some(initializer) =
            super::activation::record_field_argument(owner, parameter, field, argument)
    {
        return values_overlap(
            &pairing_argument_values(test, &initializer, scope),
            &extract_literals(&right),
        );
    }
    false
}

/// #19523: the first argument of an owner call that passes a cast, when every
/// related test calls the owner directly and every such call passes a cast
/// argument (`over(-1i64 as u32)`). ripr does not resolve what the cast
/// yields, so none of those calls is shown to reach the changed boundary. A
/// test that reaches the owner some other way (a helper) leaves the reading
/// alone.
pub(in crate::analysis) fn every_owner_call_casts_an_argument(
    owner: &FunctionSummary,
    tests: &[&TestSummary],
) -> Option<String> {
    if owner.impl_context != crate::analysis::facts::FunctionImplContext::Free {
        return None;
    }
    let mut example = None;
    for test in tests {
        let sites = owner_call_sites(test.body.as_str(), owner);
        if sites.is_empty() {
            return None;
        }
        // #19606 review: the call-site and argument splits are string-aware
        // but not comment-aware, so a quote inside a comment can make a real
        // cast look like string text. A test body holding any comment keeps
        // the raw reading. So does one holding a quote character literal
        // (`'"'`, `b'"'`, `'\"'`). The splits now read those literals whole
        // (#7990), so these two markers are only a conservative backstop.
        let commented = ["//", "/*", "'\"", "'\\\""]
            .iter()
            .any(|marker| test.body.contains(marker));
        for arguments in sites {
            // A literal the target type keeps (`10u8 as u32`) is as resolved
            // as the literal itself.
            let cast = arguments.iter().find(|argument| {
                argument_has_cast_keyword(argument, commented)
                    && !literal_cast::is_exact_literal_cast(argument)
            })?;
            example.get_or_insert_with(|| format!("{}({cast})", owner.name));
        }
    }
    example
}

/// Whether `argument` spells `as` in code: a word inside a string, byte
/// string, raw string or character literal (`over("sold as is")`) is not a
/// cast (#19606). When the test body holds a comment (`raw_only`), or the
/// fragment leaves a string open, the raw text is read: a hidden cast would
/// lift the refusal.
fn argument_has_cast_keyword(argument: &str, raw_only: bool) -> bool {
    let code = (!raw_only)
        .then(|| crate::analysis::extract::mask_closed_fragment(argument))
        .flatten();
    super::reveal::contains_as_whole_word(code.as_deref().unwrap_or(argument), "as")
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
    let lists = owner_call_argument_lists(text, &owner.name);
    if owner.impl_context != crate::analysis::facts::FunctionImplContext::Free {
        return lists.into_iter().map(|(_, arguments)| arguments).collect();
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    lists
        .into_iter()
        .filter(|(at, _)| super::related_tests::is_free_function_call_at(&masked, *at, &owner.name))
        .map(|(_, arguments)| arguments)
        .collect()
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
            if (before.is_ascii_alphanumeric() || !before.is_ascii()) || before == b'_' {
                from = abs + name.chars().next().map_or(1, char::len_utf8);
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
            !((before.is_ascii_alphanumeric() || !before.is_ascii()) || before == b'_')
        };
        let end = abs + name.len();
        let after_ok = end >= text.len() || {
            let after = text.as_bytes()[end];
            !((after.is_ascii_alphanumeric() || !after.is_ascii()) || after == b'_')
        };
        if before_ok && after_ok {
            return Some(abs);
        }
        from = abs + name.chars().next().map_or(1, char::len_utf8);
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
            !((before.is_ascii_alphanumeric() || !before.is_ascii()) || before == b'_')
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
    let trimmed = crate::analysis::syntax::dereferenced_identifier(argument);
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

/// Top-level arithmetic or non-fallback compound shapes that mint false
/// activation `==` facts from buried scalars (#6668, #19887 review).
fn argument_is_computed_activation_shape(argument: &str) -> bool {
    let argument = argument.trim();
    if argument_is_whole_scalar_literal(argument) || argument_is_activation_fallback_shape(argument)
    {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(argument);
    let trimmed = masked.trim();
    if trimmed.starts_with("if ") || trimmed.contains(" else ") {
        return true;
    }
    masked.contains(['*', '/', '+', '%', '-'])
        && masked
            .bytes()
            .any(|byte| byte.is_ascii_digit() || byte == b'(')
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
                || pairs_empty_vec_argument(owner, &probe.expression, argument)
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
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
}

fn argument_is_whole_scalar_literal(argument: &str) -> bool {
    if argument == "true" || argument == "false" {
        return true;
    }
    if argument_is_whole_quoted_literal(argument) {
        return true;
    }
    if argument_is_whole_byte_string_literal(argument) {
        return true;
    }
    argument_is_whole_numeric_literal(argument)
}

/// Whether `text` is exactly one byte-string or byte-char literal (`b".."`,
/// `br".."`, `br#".."#`, `b'..'`). A `b` inside an identifier or a longer
/// expression is not read (#19887).
pub(in crate::analysis) fn argument_is_whole_byte_string_literal(text: &str) -> bool {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'b') {
        return false;
    }
    if bytes.len() > 1 {
        let next = bytes[1];
        if (next.is_ascii_alphanumeric() || next == b'_') && next != b'r' {
            return false;
        }
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    if masked.len() != text.len() {
        return false;
    }
    byte_literal_token(text).is_some()
}

fn byte_literal_token(text: &str) -> Option<()> {
    let bytes = text.as_bytes();
    let mut idx = 1usize;
    if bytes.get(idx) == Some(&b'r') {
        idx += 1;
    }
    let hashes = bytes[idx..]
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    idx += hashes;
    match *bytes.get(idx)? {
        b'\'' => {
            let mut escaped = false;
            for (offset, &byte) in bytes[idx + 1..].iter().enumerate() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if byte == b'\\' {
                    escaped = true;
                    continue;
                }
                if byte == b'\'' {
                    return (idx + 1 + offset + 1 == bytes.len()).then_some(());
                }
            }
            None
        }
        b'"' => {
            let closer = format!("\"{}", "#".repeat(hashes));
            if !text.ends_with(&closer) {
                return None;
            }
            if bytes.len() < idx + 1 + closer.len() {
                return None;
            }
            let body = &bytes[idx + 1..bytes.len() - closer.len()];
            let mut escaped = false;
            for &byte in body {
                if escaped {
                    escaped = false;
                    continue;
                }
                if byte == b'\\' {
                    escaped = true;
                    continue;
                }
                if byte == b'"' && hashes == 0 {
                    return None;
                }
            }
            Some(())
        }
        _ => None,
    }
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
    let number = |value: &str| value.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-');
    left.iter().any(|value| {
        right.contains(value)
            || (number(value)
                && right
                    .iter()
                    .any(|other| number(other) && value.replace('_', "") == other.replace('_', "")))
    })
}

/// Infection already recorded that this owner-call line sits on the boundary
/// (`left == right` from named constants, helper hops, or local bindings).
/// #14726: a row located in another file never marks this test's call.
/// Lines repeat across test files (`tests/a.rs:5` and `tests/b.rs:5`), so a
/// boundary input another file's test feeds would otherwise pair with an
/// assertion that never runs it. A row without a recorded file keeps the
/// line rule, as before.
fn assertion_activation_marks_boundary_call(
    activation: &ActivationEvidence,
    test: &TestSummary,
    assertion: &OracleFact,
    call: &CallFact,
) -> bool {
    let assertion_span = assertion_physical_span(test, assertion);
    activation.observed_values.iter().any(|fact| {
        fact.file.as_deref().is_none_or(|file| file == test.file)
            && fact.value.contains(" == ")
            && activation_fact_text_pairs_call(fact.text.as_str(), call.text.as_str())
            && (activation_fact_line_pairs_call(fact.line, call)
                || assertion_span.contains(&fact.line))
    })
}

fn activation_marks_boundary_call(
    activation: &ActivationEvidence,
    call: &CallFact,
    test_file: &std::path::Path,
) -> bool {
    activation.observed_values.iter().any(|fact| {
        activation_fact_line_pairs_call(fact.line, call)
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
mod tests;
