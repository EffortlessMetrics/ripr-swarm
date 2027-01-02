use crate::domain::{OracleKind, OracleStrength};

use super::arguments::{
    assertion_oracle_text, boolean_assertion_macro_condition, ensure_assertion_arguments,
    is_unguarded_wildcard_assertion, outer_assertion_condition,
};
use super::bool_operands::{
    BoolOperandReading, bool_literal_comparison_reading, contains_unread_pattern_operand,
    unread_pattern_conjunct_rest,
};
use super::pattern_admission::{LocalDecls, pattern_assertion_classification_in};
use super::patterns::{
    PatternPolarity, asserted_outcome_independent_of_owner, contains_negated_pattern,
    deciding_disjunction_conjunct_rest, has_deciding_disjunction, has_top_level_exact_equality,
    inequality_has_struct_literal_operand, is_broad_error_assertion,
    is_clear_exact_custom_assertion_helper, is_comparison_shaped_custom_assertion,
    is_custom_assertion_helper, is_duplicative_comparison, is_duplicative_equality_assertion,
    is_effect_observer_subject_assertion, is_exact_error_variant_assertion,
    is_exact_membership_any_assertion, is_exact_value_assertion, is_inequality_macro_assertion,
    is_inequality_named_assertion_helper, is_inequality_named_assertion_macro,
    is_inequality_only_comparison, is_mock_expectation_line, is_negated_pattern_assertion,
    is_observer_named_assertion_helper, is_smoke_check, is_snapshot_assertion,
    is_whole_object_equality_assertion, negated_pattern_conjunct_rest, pattern_comparison_polarity,
    pattern_conjunct_assertions, tests_both_sides,
};

/// A relation that pins no value (RIPR-SPEC-0231 rules 1 and 4).
const RELATION: OracleClassification = OracleClassification {
    kind: OracleKind::RelationalCheck,
    strength: OracleStrength::Weak,
};

/// RIPR-SPEC-0231 rule 1: an inequality shows only that the value is not one
/// alternative, so it never earns an exact kind or strong strength.
const INEQUALITY: OracleClassification = OracleClassification {
    kind: OracleKind::RelationalCheck,
    strength: OracleStrength::Weak,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OracleClassification {
    pub(crate) kind: OracleKind,
    pub(crate) strength: OracleStrength,
}

pub(crate) fn classify_assertion(line: &str) -> OracleClassification {
    classify_assertion_against(line, &LocalDecls::default())
}

/// Classify the synthetic `assert!` twin of a terminal Err-return guard
/// (#3284). Guard twins keep the pre-#20467 reading for bare `assert!(lhs ==
/// concrete)` so harness guards do not masquerade as strong exact-value
/// assertions in repair guidance (#20467, `owner_return_pin_err_guard`).
pub(crate) fn classify_err_return_guard_twin(line: &str) -> OracleClassification {
    downgrade_concrete_bang_promotion(classify_assertion(line), line)
}

/// Peel-off and guard paths keep relational readings for bare `assert!(lhs ==
/// concrete)` even when the lone conjunct would earn #20467 promotion.
pub(crate) fn downgrade_concrete_bang_promotion(
    classification: OracleClassification,
    assertion: &str,
) -> OracleClassification {
    if classification.kind == OracleKind::ExactValue
        && classification.strength == OracleStrength::Strong
        && super::patterns::boolean_assertion_with_concrete_equality(assertion)
    {
        RELATION
    } else {
        classification
    }
}

/// RIPR-SPEC-0231 rule 3 (#6737): classify `line` using `struct` / `enum`
/// declarations from the same source. A unique local `struct Cfg` or
/// single-variant `enum Only { Value }` shows `Cfg { .. }` and `Only::Value`
/// as `relational_check` / weak; unresolved paths keep today's exact reading.
pub(crate) fn classify_assertion_with(line: &str, decls: &LocalDecls) -> OracleClassification {
    classify_assertion_against(line, decls)
}

/// One-shot form of [`classify_assertion_with`]. Callers that classify many
/// assertions of one file build the table once: building it masks the whole
/// file, and comparing the source to find a cached table is itself linear, so
/// either per assertion makes a test file's cost quadratic in its size.
#[cfg(test)]
pub(crate) fn classify_assertion_in(line: &str, decl_source: &str) -> OracleClassification {
    classify_assertion_with(line, &LocalDecls::from_source(decl_source))
}

/// #14810: an assertion compared with a local the test body binds only to an
/// unfilled placeholder macro (`let expected: i32 = todo!(..)`) pins no
/// expected value, so it earns no strong credit. `ripr agent stub --write`
/// writes exactly this shape, and crediting it tells an agent that wrote the
/// stub that the gap is closed. A strong, medium or weak reading is lowered.
/// #14882: a weak `relational_check` is lowered too, because the owner
/// return pin raises `assert!(price(100) == expected)` or the terminal guard
/// `if price(100) != expected { return Err(..) }` to strong relative to the
/// probe. A smoke or none reading claims no comparison and keeps its kind.
pub(crate) fn without_unfilled_expected(
    classification: OracleClassification,
    assertion: &str,
    placeholders: &std::collections::BTreeSet<String>,
) -> OracleClassification {
    if !matches!(
        classification.strength,
        OracleStrength::Strong | OracleStrength::Medium | OracleStrength::Weak
    ) {
        return classification;
    }
    // #14810 round 3: match against the assertion's semantic operands, not
    // the whole text, and mask what is not a read. The diagnostic message is
    // not a read; a string literal, a comment and an escaped `{{expected}}`
    // are not reads; a `format!("{expected}")` interpolation is. Unknown
    // helpers keep the whole-text fallback.
    if !assertion_reads_placeholder(assertion, placeholders) {
        return classification;
    }
    OracleClassification {
        kind: OracleKind::Unknown,
        strength: OracleStrength::Unknown,
    }
}

/// True when the assertion's semantic operands read one of `placeholders`.
/// This is the one read test for the #14810 lowering and for the disclosure
/// note that explains it (#14883), so a word in the diagnostic message, a
/// string literal or a comment cannot earn the note without the lowering.
pub(crate) fn assertion_reads_placeholder(
    assertion: &str,
    placeholders: &std::collections::BTreeSet<String>,
) -> bool {
    if placeholders.is_empty() && !super::placeholder_scope::mentions_placeholder(assertion) {
        return false;
    }
    let Some(operand_text) = assertion_oracle_text(assertion) else {
        // Unknown helpers retain their whole-expression read, including the
        // receiver of a method such as `expected.assert_eq(actual)`.
        return text_reads_placeholder(assertion, placeholders);
    };
    let introduces_scope = operand_text.contains('|')
        || operand_text
            .split(|ch: char| ch != '_' && !crate::analysis::is_name_letter(ch))
            .any(|word| matches!(word, "let" | "match" | "for"));
    if introduces_scope
        && let Some(open) = operand_text.find('(')
        && let Some(operands) = super::arguments::delimited_contents_at(&operand_text, open)
        && let Some(read) = super::placeholder_scope::scoped_operand_read(&operands, placeholders)
    {
        return read;
    }
    text_reads_placeholder(&operand_text, placeholders)
}

pub(super) fn text_reads_placeholder(
    operand_text: &str,
    placeholders: &std::collections::BTreeSet<String>,
) -> bool {
    let masked = mask_assertion_reads(operand_text);
    placeholders
        .iter()
        .any(|name| reads_local_name(&masked, name))
}

/// [`without_unfilled_expected`] for a caller that holds the kind and strength
/// as separate fields (the line-scanned oracle path, #14810 round 3).
pub(crate) fn without_unfilled_expected_parts(
    kind: OracleKind,
    strength: OracleStrength,
    assertion: &str,
    placeholders: &std::collections::BTreeSet<String>,
) -> (OracleKind, OracleStrength) {
    let classification = without_unfilled_expected(
        OracleClassification { kind, strength },
        assertion,
        placeholders,
    );
    (classification.kind, classification.strength)
}

/// Whether `masked` reads `name` as a local: a whole identifier that is not a
/// member or path segment. `fixture.expected` and `Self::expected` name a
/// field and an item, not the local `expected`; `expected.field` and
/// `&expected` read it (#14882 review).
fn reads_local_name(masked: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch == '_' || crate::analysis::is_name_letter(ch);
    let mut start = 0;
    while let Some(offset) = masked[start..].find(name) {
        let at = start + offset;
        let end = at + name.len();
        start = end;
        let before = masked[..at].chars().next_back();
        let after = masked[end..].chars().next();
        if before.is_some_and(is_ident) || after.is_some_and(is_ident) {
            continue;
        }
        let prefix = masked[..at].trim_end();
        let member = prefix.ends_with('.') && !prefix.ends_with("..");
        if member || prefix.ends_with("::") {
            continue;
        }
        return true;
    }
    false
}

/// Is the next literal in the template slot of a standard formatting macro?
fn opens_format_string(prefix: &str, raw: bool) -> bool {
    let prefix = prefix.trim_end();
    let (before, destination) = if let Some(head) = prefix.strip_suffix(',') {
        let mut depth = 0usize;
        let open = head.rfind(|ch| match ch {
            ')' | ']' | '}' => {
                depth += 1;
                false
            }
            '(' | '[' | '{' if depth > 0 => {
                depth -= 1;
                false
            }
            '(' | '[' | '{' | ',' => depth == 0,
            _ => false,
        });
        let Some(open) = open else { return false };
        if head.as_bytes()[open] == b',' {
            return false;
        }
        (&head[..open], true)
    } else if let Some(head) = prefix.strip_suffix(['(', '[', '{']) {
        (head, false)
    } else {
        return false;
    };
    let Some(path) = before.trim_end().strip_suffix('!') else {
        return false;
    };
    let name = path
        .trim_end()
        .rsplit(|ch: char| !(ch == '_' || crate::analysis::is_name_letter(ch)))
        .next();
    // An unresolved macro can be an imported formatting alias. Preserve the
    // previous conservative read for quoted templates. Raw literals require
    // a recognized formatting slot before braces count as captures.
    if !raw && !destination {
        return true;
    }
    if destination {
        matches!(name, Some("write" | "writeln"))
    } else {
        matches!(
            name,
            Some(
                "format"
                    | "format_args"
                    | "print"
                    | "println"
                    | "eprint"
                    | "eprintln"
                    | "panic"
                    | "unreachable"
                    | "todo"
                    | "unimplemented"
            )
        )
    }
}

fn mask_assertion_reads(text: &str) -> String {
    let (masked, spans) = super::super::mask::mask_with_string_spans(text);
    let mut reads = masked.clone();
    for (open, close, raw) in spans {
        let prefix = if raw {
            text[..open]
                .trim_end_matches('#')
                .strip_suffix('r')
                .unwrap_or(&text[..open])
                .len()
        } else {
            open
        };
        if !opens_format_string(&masked[..prefix], raw) {
            continue;
        }
        let mut content = &text[open + 1..close];
        while let Some((_, after)) = content.split_once('{') {
            if let Some(rest) = after.strip_prefix('{') {
                content = rest;
                continue;
            }
            let Some((field, rest)) = after.split_once('}') else {
                break;
            };
            reads.push(' ');
            reads.push_str(field);
            content = rest;
        }
    }
    reads
}

fn classify_assertion_against(line: &str, decls: &LocalDecls) -> OracleClassification {
    // The operand readers below peel one wrapper, block or prefix operator
    // per pass and scan the rest of the text each time. An assertion past the
    // Rust nesting budget only reaches them from a file the syntax-tree parse
    // already refused; reading it took minutes and then overflowed the stack
    // (#20412). It is unread here too: no kind and no strength are claimed.
    if crate::analysis::syntax::rust_nesting_refusal(line).is_some() {
        return OracleClassification {
            kind: OracleKind::Unknown,
            strength: OracleStrength::Unknown,
        };
    }
    // Preserve the full outer-assertion boundary before semantic operand
    // projection removes wrappers or trailing tokens from the input.
    let scalar_integer_relation = outer_assertion_condition(line)
        .as_deref()
        .is_some_and(is_scalar_integer_relation);
    // Diagnostic expressions must not manufacture a trusted error kind before
    // reveal decides whether this oracle observes the changed error path.
    let oracle_text = assertion_oracle_text(line);
    let line = oracle_text.as_deref().unwrap_or(line);
    if is_unguarded_wildcard_assertion(line) {
        return OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        };
    }
    // RIPR-SPEC-0231 rule 1 (#7598): a comparison, disjunction or chain
    // compared with a boolean literal reads as what it asserts, so
    // `assert_eq!(r == Err(E::Bad), false)` is the inequality it states.
    match bool_literal_comparison_reading(line) {
        Some(BoolOperandReading::Capped) => {
            return capped_at_inequality(classify_non_negated_assertion(
                line,
                scalar_integer_relation,
                decls,
            ));
        }
        Some(BoolOperandReading::Chain(chain)) => {
            let whole = classify_non_negated_assertion(line, scalar_integer_relation, decls);
            let chain = classify_assertion_against(&chain, decls);
            // Rule 3 only lowers a reading, never raises it.
            return if chain.strength.rank() < whole.strength.rank() {
                chain
            } else {
                whole
            };
        }
        Some(BoolOperandReading::Rest(rest)) => {
            // The pinning conjuncts decide the kind, but the reading never
            // rises above what the rules below give the whole assertion: a
            // dropped compared or negated pattern still caps it
            // (`a == b && matches!(..) == false`). A tie takes the rest,
            // unlike `Chain`, because the fix is a kind change at equal
            // strength.
            let whole = classify_after_bool_reading(line, scalar_integer_relation, decls);
            let rest = classify_assertion_against(&rest, decls);
            let picked = if rest.strength.rank() <= whole.strength.rank() {
                rest
            } else {
                whole
            };
            if pattern_comparison_polarity(line) == Some(PatternPolarity::NotPositive) {
                return capped_at_inequality(picked);
            }
            return picked;
        }
        None => {}
    }
    classify_after_bool_reading(line, scalar_integer_relation, decls)
}

/// The reading of an assertion that no bool-literal comparison rule
/// decided: the pattern, negation and whole-condition rules.
fn classify_after_bool_reading(
    line: &str,
    scalar_integer_relation: bool,
    decls: &LocalDecls,
) -> OracleClassification {
    // A negated pattern takes rule 1 before any pattern-reading step, so
    // `!matches!(r, Err(E::X))` never reads as the variant it excludes.
    if is_negated_pattern_assertion(line) {
        return INEQUALITY;
    }
    // In a top-level `&&` chain the negated pattern pins nothing, so the
    // other conjuncts decide (`!matches!(r, Err(E::X)) && score == 4` reads
    // as `score == 4`). A negation anywhere else caps the whole reading.
    if let Some(rest) = negated_pattern_conjunct_rest(line) {
        return if rest.is_empty() {
            INEQUALITY
        } else {
            let classification = classify_assertion_against(&rest, decls);
            if rest.starts_with("assert!")
                || rest.starts_with("debug_assert!")
                || rest.starts_with("prop_assert!")
            {
                downgrade_concrete_bang_promotion(classification, &rest)
            } else {
                classification
            }
        };
    }
    // A conjunct whose `matches!` sits under an unread operator, call or
    // `if` pins nothing, but the other conjuncts are still required, so
    // they decide, as beside a negated pattern (#7598).
    if let Some(rest) = unread_pattern_conjunct_rest(line) {
        return if rest.is_empty() {
            INEQUALITY
        } else {
            classify_assertion_against(&rest, decls)
        };
    }
    // A parenthesized `&&` conjunct that a `||` decides pins nothing, so the
    // other conjuncts decide, as beside a negated pattern; with nothing else
    // left the group is only a relation (#7558). The rest's own reading is
    // kept, never lifted, so rule 1 never raises a strength.
    if let Some(rest) = deciding_disjunction_conjunct_rest(line) {
        return if rest.is_empty() {
            RELATION
        } else {
            classify_assertion_against(&rest, decls)
        };
    }
    // A `matches!` compared with `==` or `!=` reads as the pattern only with
    // positive polarity against a boolean literal (`== true`, `!= false`);
    // any other comparison (`!= true`, `== !true`, `== flag`) excludes the
    // pattern or cannot be resolved, so it caps the reading like a negated
    // condition (`!matches!(..)` anywhere, or `matches!(..).not()`).
    let polarity = pattern_comparison_polarity(line);
    if contains_negated_pattern(line)
        || contains_unread_pattern_operand(line)
        || polarity == Some(PatternPolarity::NotPositive)
    {
        return capped_at_inequality(classify_non_negated_assertion(
            line,
            scalar_integer_relation,
            decls,
        ));
    }
    // An inequality-named helper is recognized before any exact-kind step,
    // so a `matches!` or `Err(..)` among its arguments cannot lend it the
    // exact kind it denies (`assert_not_equal(matches!(r, Err(E::X)), true)`).
    // Capping, not replacing, keeps an unknown helper reading unknown, and a
    // mock or side-effect observer (`mock.assert_not_called()`,
    // `assert_not_sent(..)`) keeps its observer reading.
    if is_inequality_named_assertion_helper(line) || is_inequality_named_assertion_macro(line) {
        let classification = classify_non_negated_assertion(line, scalar_integer_relation, decls);
        // A call-count or observation helper keeps its own reading: a mock
        // verification stays `mock_expectation` / medium, and a free helper
        // that rule 5 gives no observer credit (`assert_not_sent(..)`, like
        // `assert_sent(..)`) stays unknown rather than becoming a relation.
        if is_observer_named_assertion_helper(line) {
            return if classification.kind == OracleKind::MockExpectation {
                classification
            } else {
                capped_at_inequality(classification)
            };
        }
        // A comparison-shaped call (`assert_not_equal(a, b)`) is a relation
        // even though its name earns no exact-helper credit.
        if classification.kind == OracleKind::Unknown && is_comparison_shaped_custom_assertion(line)
        {
            return INEQUALITY;
        }
        return capped_at_inequality(classification);
    }
    classify_non_negated_assertion(line, scalar_integer_relation, decls)
}

/// RIPR-SPEC-0231 rule 1: whether the assertion only shows its value differs
/// from one alternative (`assert_ne!`, `debug_assert_ne!`, a whole
/// `!matches!(..)` condition, a `matches!` comparison that is not positive
/// polarity, a negated pattern that caps a compound condition, an
/// inequality-named `assert_*` helper or macro that is not a mock or
/// side-effect observer, a boolean-valued operand that a boolean literal
/// caps (#7598), a `matches!` under an unread operator, call or `if`, or a
/// boolean condition whose only comparison is `!=` and is not a positive
/// pattern comparison). Reveal reads this so a probe-family override can never lift an
/// inequality above its classified strength.
pub(crate) fn is_inequality_assertion(line: &str) -> bool {
    let oracle_text = assertion_oracle_text(line);
    let line = oracle_text.as_deref().unwrap_or(line);
    let polarity = pattern_comparison_polarity(line);
    is_inequality_macro_assertion(line)
        || bool_literal_comparison_reading(line) == Some(BoolOperandReading::Capped)
        || unread_pattern_conjunct_rest(line).map_or_else(
            || contains_unread_pattern_operand(line),
            |rest| rest.is_empty(),
        )
        || is_negated_pattern_assertion(line)
        || polarity == Some(PatternPolarity::NotPositive)
        || (contains_negated_pattern(line)
            && negated_pattern_conjunct_rest(line).is_none()
            && deciding_disjunction_conjunct_rest(line).is_none())
        || ((is_inequality_named_assertion_helper(line)
            || is_inequality_named_assertion_macro(line))
            && classify_assertion(line).kind != OracleKind::MockExpectation)
        || (polarity != Some(PatternPolarity::Positive)
            && boolean_assertion_macro_condition(line)
                .is_some_and(|(_, condition)| is_inequality_only_comparison(&condition)))
}

/// RIPR-SPEC-0231 rule 1 as a ceiling: an inequality never reads above weak,
/// and a reading already at or below weak keeps its kind and strength.
fn capped_at_inequality(classification: OracleClassification) -> OracleClassification {
    if classification.strength.rank() > INEQUALITY.strength.rank() {
        INEQUALITY
    } else {
        classification
    }
}

fn classify_non_negated_assertion(
    line: &str,
    scalar_integer_relation: bool,
    decls: &LocalDecls,
) -> OracleClassification {
    let whole = classify_whole_condition(line, scalar_integer_relation, decls);
    // RIPR-SPEC-0231 rule 3 (#7695): without a pinning `==` conjunct (rule
    // 1), a `&&` chain is no stronger than its strongest conjunct read alone,
    // so a `matches!` in the chain keeps its pattern's reading instead of
    // earning `exact_value` / strong whatever the pattern
    // (`assert!(ready && matches!(r, Ok(_)))`). A pinning `==` keeps the
    // chain's reading: the test does fix that value, and lowering it could
    // turn a real discriminator into an actionable gap. It only lowers.
    let pins_by_equality = boolean_assertion_macro_condition(line)
        .is_some_and(|(_, condition)| has_top_level_exact_equality(&condition));
    let Some(conjuncts) = pattern_conjunct_assertions(line).filter(|_| !pins_by_equality) else {
        return whole;
    };
    let readings = conjuncts
        .iter()
        .map(|conjunct| classify_assertion_against(conjunct, decls))
        .collect::<Vec<_>>();
    let Some(rank) = readings.iter().map(|reading| reading.strength.rank()).max() else {
        return whole;
    };
    if rank > whole.strength.rank() {
        return whole;
    }
    // The chain keeps its kind only when a conjunct earns that kind at the
    // same strength alone, so an irrefutable `Ok(_) | Err(_)` conjunct
    // cannot lend the chain `broad_error` from its `Err` text.
    let strongest = readings
        .iter()
        .filter(|reading| reading.strength.rank() == rank)
        .collect::<Vec<_>>();
    if strongest.iter().any(|reading| **reading == whole) {
        return whole;
    }
    strongest
        .first()
        .map_or(whole.clone(), |reading| (*reading).clone())
}

fn classify_whole_condition(
    line: &str,
    scalar_integer_relation: bool,
    decls: &LocalDecls,
) -> OracleClassification {
    // RIPR-SPEC-0231 rules 2 and 3: a whole-pattern assertion is only as
    // strong as its pattern, ahead of every step that reads `matches!`.
    if let Some(classification) = pattern_assertion_classification_in(line, decls) {
        return classification;
    }
    if let Some(classification) = classify_fallible_assertion(line) {
        return classification;
    }
    // #12359 / #12610: an `Err(..)` the test hands to a value-supplying
    // adapter (`or`, `ok_or`, ..), or an error read taken through an adapter
    // that replaces the owner's error (`.map_err(|_| E::V).unwrap_err()`), is
    // the test's own value, so equality with it passes whatever error the
    // owner returns. It pins no variant and no value, so no kind may read it
    // as exact, on any seam.
    if asserted_outcome_independent_of_owner(line) {
        return RELATION;
    }
    // RIPR-SPEC-0231 rule 1 (#7558): a boolean assertion decided by an `||`
    // passes whenever one arm does, so no `matches!`, error variant or
    // equality in one arm earns an exact kind.
    let disjunction = boolean_assertion_macro_condition(line)
        .is_some_and(|(_, condition)| has_deciding_disjunction(&condition));
    let inequality_macro = is_inequality_macro_assertion(line);
    if inequality_macro && is_exact_error_variant_assertion(line) {
        INEQUALITY
    } else if is_exact_error_variant_assertion(line) && !disjunction {
        OracleClassification {
            kind: OracleKind::ExactErrorVariant,
            strength: OracleStrength::Strong,
        }
    } else if tests_both_sides(line) {
        // RIPR-SPEC-0231 rule 4: a condition that tests both sides accepts
        // every value, so it is neither a broad error nor a smoke check.
        OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        }
    } else if is_broad_error_assertion(line) {
        // `ready || r.is_err()` passes without an error: only a relation.
        if disjunction {
            RELATION
        } else {
            OracleClassification {
                kind: OracleKind::BroadError,
                strength: OracleStrength::Weak,
            }
        }
    } else if is_duplicative_equality_assertion(line) {
        OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        }
    } else if inequality_macro && is_whole_object_equality_assertion(line) {
        // A struct literal keeps its kind with no field credit (RIPR-SPEC-0225);
        // a closure or block operand is only a relation.
        if inequality_has_struct_literal_operand(line) {
            OracleClassification {
                kind: OracleKind::WholeObjectEquality,
                strength: OracleStrength::Weak,
            }
        } else {
            INEQUALITY
        }
    } else if is_whole_object_equality_assertion(line) && !disjunction {
        OracleClassification {
            kind: OracleKind::WholeObjectEquality,
            strength: OracleStrength::Strong,
        }
    } else if inequality_macro {
        INEQUALITY
    } else if is_exact_value_assertion(line) && !disjunction {
        OracleClassification {
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
        }
    } else if is_snapshot_assertion(line) {
        // `assert!(ready || { assert_snapshot!(v); true })` may never run
        // the snapshot, so a deciding `||` earns no snapshot credit either.
        if disjunction {
            RELATION
        } else {
            OracleClassification {
                kind: OracleKind::Snapshot,
                strength: OracleStrength::Medium,
            }
        }
    } else if is_smoke_check(line) {
        OracleClassification {
            kind: OracleKind::SmokeOnly,
            strength: OracleStrength::Smoke,
        }
    } else if scalar_integer_relation {
        OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        }
    } else if is_mock_expectation_line(line) || is_effect_observer_subject_assertion(line) {
        // `assert!(ready || events_sent.contains(&id))` passes without the
        // observation, so a deciding `||` earns no observer credit either.
        if disjunction {
            RELATION
        } else {
            OracleClassification {
                kind: OracleKind::MockExpectation,
                strength: OracleStrength::Medium,
            }
        }
    } else if is_clear_exact_custom_assertion_helper(line) {
        OracleClassification {
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
        }
    } else if is_custom_assertion_helper(line) {
        OracleClassification {
            kind: OracleKind::Unknown,
            strength: OracleStrength::Unknown,
        }
    } else if is_exact_membership_any_assertion(line) {
        // RIPR-SPEC-0231 rule 7 (#6991): an exact-equality `.any()`
        // membership check fails for any wrong member value, so it pins
        // an exact value. It sits after the custom-helper steps and
        // before the bare-`assert!` catch-all below, which keeps every
        // wider `.any()` shape (and `.contains()`) weak.
        OracleClassification {
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
        }
    } else if line.contains("> 0")
        || line.contains('<')
        || line.contains('>')
        || line.contains("is_empty")
        || line.contains("contains")
        || line.contains("assert!")
    {
        OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        }
    } else {
        OracleClassification {
            kind: OracleKind::Unknown,
            strength: OracleStrength::Unknown,
        }
    }
}

/// Recognize only one complete path/field versus decimal integer condition.
/// This is syntactic evidence, not integer type inference or call resolution.
fn is_scalar_integer_relation(condition: &str) -> bool {
    let mut expression = condition.trim();
    while let Some(inner) = super::arguments::parenthesized_contents(expression) {
        expression = inner.trim();
    }
    let mut comparator = None;
    for (index, byte) in expression.bytes().enumerate() {
        if matches!(byte, b'<' | b'>') {
            if comparator.is_some() {
                return false;
            }
            let width = usize::from(expression.as_bytes().get(index + 1) == Some(&b'=')) + 1;
            comparator = Some((index, width));
        }
    }
    let Some((index, width)) = comparator else {
        return false;
    };
    let left = expression.get(..index).unwrap_or_default().trim();
    let right = expression.get(index + width..).unwrap_or_default().trim();
    (is_simple_path(left) && is_decimal_integer(right))
        || (is_decimal_integer(left) && is_simple_path(right))
}

fn is_simple_path(text: &str) -> bool {
    if text.is_empty() || text.starts_with('.') || text.ends_with('.') || text.ends_with(':') {
        return false;
    }
    text.replace("::", ".").split('.').all(|segment| {
        let mut bytes = segment.bytes();
        bytes.next().is_some_and(|first| {
            (first.is_ascii_alphabetic() || !first.is_ascii()) || first == b'_'
        }) && bytes.all(|byte| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_')
    })
}

fn is_decimal_integer(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn classify_fallible_assertion(line: &str) -> Option<OracleClassification> {
    let condition = ensure_assertion_arguments(line)?.into_iter().next()?;
    // Rule 1 at step 0: `!=` as the only comparison is a relation, even
    // against an error variant or a `matches!` operand it excludes. A
    // positive-polarity pattern comparison (`matches!(..) != false`) asserts
    // the pattern and is not an inequality.
    if is_inequality_only_comparison(&condition)
        && pattern_comparison_polarity(line) != Some(PatternPolarity::Positive)
    {
        return Some(INEQUALITY);
    }
    // A deciding `||` passes whenever one arm does, so neither an error
    // variant nor an `==` in one arm pins the value (#7558).
    let disjunction = has_deciding_disjunction(&condition);
    if is_exact_error_variant_assertion(&condition) && !disjunction {
        Some(OracleClassification {
            kind: OracleKind::ExactErrorVariant,
            strength: OracleStrength::Strong,
        })
    } else if tests_both_sides(&condition) {
        Some(OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        })
    } else if is_broad_error_assertion(&condition) {
        Some(if disjunction {
            RELATION
        } else {
            OracleClassification {
                kind: OracleKind::BroadError,
                strength: OracleStrength::Weak,
            }
        })
    } else if ((is_exact_value_assertion(&condition) && !disjunction)
        || has_top_level_exact_equality(&condition))
        && !is_duplicative_comparison(&condition)
    {
        Some(OracleClassification {
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
        })
    } else if is_smoke_check(&condition) {
        Some(OracleClassification {
            kind: OracleKind::SmokeOnly,
            strength: OracleStrength::Smoke,
        })
    } else {
        Some(OracleClassification {
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
        })
    }
}

#[cfg(test)]
mod tests;
